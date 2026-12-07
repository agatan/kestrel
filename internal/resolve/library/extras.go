package library

// Deserialized data the sema symbols have no field for yet, kept in process-wide side tables
// keyed by symbol (port of crates/kestrel_resolve/src/library/extras.rs).

import (
	"sync"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/sema"
)

// ContainerSource is where a library declaration came from: KotlinJvmBinarySourceElement
// (classes) / JvmPackagePartSource (top-level callables and type aliases). Checkers use it for
// incompatible / pre-release / unstable binary diagnostics and JVM names.
type ContainerSource struct {
	Root classpath.RootKey
	// InternalName is the JVM internal name of the class file
	// (kotlin/collections/CollectionsKt___CollectionsKt).
	InternalName string
	// FacadeInternalName is the multifile facade of a multifile class part ("" for none).
	FacadeInternalName string
	MetadataVersion    metadata.MetadataVersion
	// IsIncompatible: incompatibility != null, the metadata version is not compatible with
	// the language version.
	IsIncompatible bool
	// IsPreRelease is KotlinClassHeader.isPreRelease (whether it hides the class depends on
	// the compiler settings, decided by the checker).
	IsPreRelease          bool
	IsUnstableJvmIrBinary bool
	// ClassVersion is FileBasedKotlinClass.classVersion: the major version of the class file.
	ClassVersion uint16
}

// ValueClassKind tells the representation of a value class.
type ValueClassKind uint8

const (
	// ValueClassInline is InlineClassRepresentation(underlyingPropertyName, underlyingType).
	ValueClassInline ValueClassKind = iota + 1
	// ValueClassFull is FullValueClassRepresentation(fields).
	ValueClassFull
)

// ValueClassField is a field of a multi-field value class.
type ValueClassField struct {
	Name sema.Name
	Type sema.TypeId
}

// ValueClassRepresentation is ValueClassRepresentation.
type ValueClassRepresentation struct {
	Kind                   ValueClassKind
	UnderlyingPropertyName sema.Name
	UnderlyingType         sema.TypeId
	// Fields of a full value class; HasFields false for abstract or sealed value classes.
	Fields    []ValueClassField
	HasFields bool
}

// ReturnValueStatus is ReturnValueStatus (@MustUseReturnValue / @IgnorableReturnValue).
type ReturnValueStatus uint8

const (
	ReturnValueUnspecified ReturnValueStatus = iota
	ReturnValueMustUse
	ReturnValueExplicitlyIgnorable
)

var returnValueNames = [...]string{"Unspecified", "MustUse", "ExplicitlyIgnorable"}

func (s ReturnValueStatus) String() string { return returnValueNames[s] }

type ClassExtras struct {
	Container *ContainerSource
	// ModuleName is moduleName (JvmProtoBuf.classModuleName): the module the class was
	// compiled in, for internal visibility across binary modules ("" with HasModuleName
	// false: none).
	ModuleName    string
	HasModuleName bool
	ValueClass    *ValueClassRepresentation
	// ContextReceivers are the legacy context receivers of the class.
	ContextReceivers []sema.TypeId
	// IsNewPlaceForBodyGeneration is the -Xjvm-default mode of the class.
	IsNewPlaceForBodyGeneration bool
}

type CallableExtras struct {
	// Container of top-level callables (containerSource); nil for members (see the class).
	Container *ContainerSource
	// ReceiverAnnotations are the annotations on the extension receiver parameter.
	ReceiverAnnotations []sema.AnnotationValue
	ReturnValueStatus   ReturnValueStatus
	// HasBackingField is hasBackingFieldAttr (JVM: the property signature has a field), known
	// when HasBackingFieldKnown.
	HasBackingField      bool
	HasBackingFieldKnown bool
	// IsFromAnnotationClass is isDeserializedPropertyFromAnnotation.
	IsFromAnnotationClass bool
	// IsPrimaryConstructor: FirPrimaryConstructor rather than a secondary constructor.
	IsPrimaryConstructor bool
}

// sideTable is write-once data keyed by symbol.
type sideTable[K comparable, V any] struct {
	mu sync.RWMutex
	m  map[K]V
}

func (t *sideTable[K, V]) insert(k K, v V) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.m == nil {
		t.m = map[K]V{}
	}
	if _, ok := t.m[k]; ok {
		panic("library: side table entry recorded twice")
	}
	t.m[k] = v
}

func (t *sideTable[K, V]) get(k K) (V, bool) {
	t.mu.RLock()
	v, ok := t.m[k]
	t.mu.RUnlock()
	return v, ok
}

var (
	classExtras    sideTable[sema.ClassSymbol, *ClassExtras]
	callableExtras sideTable[sema.CallableSymbol, *CallableExtras]
	// contracts are resolvedContractDescription of deserialized functions and accessors.
	contracts sideTable[sema.CallableSymbol, *contract.ResolvedContract]
)

// ClassExtrasOf are the extras of a deserialized class (nil for other classes).
func ClassExtrasOf(s sema.ClassSymbol) *ClassExtras {
	e, _ := classExtras.get(s)
	return e
}

// CallableExtrasOf are the extras of a deserialized callable (nil for others).
func CallableExtrasOf(s sema.CallableSymbol) *CallableExtras {
	e, _ := callableExtras.get(s)
	return e
}

// ContractOf is the contract of a deserialized function or property accessor (nil: none).
func ContractOf(s sema.CallableSymbol) *contract.ResolvedContract {
	c, _ := contracts.get(s)
	return c
}
