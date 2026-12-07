package metadata

// Port of TypeTable.kt and protoTypeTableUtil.kt (Kotlin project, core/metadata, Apache License
// 2.0) via crates/kestrel_jvm/src/metadata/type_table.rs. Every type position in the protos is
// either inline (return_type) or an index into the enclosing TypeTable (return_type_id); these
// helpers return the inline type when present, else the table entry. Missing types and bad ids
// are errors instead of exceptions.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
)

// TypeTable is the types of a ProtoBuf.TypeTable with first_nullable applied.
type TypeTable struct {
	Types []proto.Type
}

// NewTypeTable applies first_nullable like TypeTable.kt. Without first_nullable the types are
// shared with the message, not copied.
func NewTypeTable(table *proto.TypeTable) *TypeTable {
	if table == nil {
		return &TypeTable{}
	}
	types := table.Type
	if table.FirstNullable.Set {
		types = make([]proto.Type, len(table.Type))
		copy(types, table.Type)
		for i := range types {
			if int64(i) >= int64(table.FirstNullable.V) {
				types[i].Nullable = proto.Opt[bool]{V: true, Set: true}
			}
		}
	}
	return &TypeTable{Types: types}
}

func (tt *TypeTable) Get(index int32) (*proto.Type, error) {
	if index < 0 || int(index) >= len(tt.Types) {
		return nil, &MetadataError{fmt.Sprintf("type table index %d out of range (%d types)", index, len(tt.Types))}
	}
	return &tt.Types[index], nil
}

func (tt *TypeTable) pick(inline *proto.Type, id proto.Opt[int32]) (*proto.Type, error) {
	if inline != nil {
		return inline, nil
	}
	if id.Set {
		return tt.Get(id.V)
	}
	return nil, nil
}

func (tt *TypeTable) required(inline *proto.Type, id proto.Opt[int32], what string) (*proto.Type, error) {
	t, err := tt.pick(inline, id)
	if err == nil && t == nil {
		err = &MetadataError{"No " + what}
	}
	return t, err
}

// list appends the inline types, or else the table entries of ids, to dst.
func (tt *TypeTable) list(dst []*proto.Type, inline []proto.Type, ids []int32) ([]*proto.Type, error) {
	if len(inline) > 0 {
		for i := range inline {
			dst = append(dst, &inline[i])
		}
		return dst, nil
	}
	for _, id := range ids {
		t, err := tt.Get(id)
		if err != nil {
			return nil, err
		}
		dst = append(dst, t)
	}
	return dst, nil
}

func (tt *TypeTable) ClassSupertypes(dst []*proto.Type, c *proto.Class) ([]*proto.Type, error) {
	return tt.list(dst, c.Supertype, c.SupertypeId)
}
func (tt *TypeTable) ClassContextReceiverTypes(dst []*proto.Type, c *proto.Class) ([]*proto.Type, error) {
	return tt.list(dst, c.ContextReceiverType, c.ContextReceiverTypeId)
}
func (tt *TypeTable) InlineClassUnderlyingType(c *proto.Class) (*proto.Type, error) {
	return tt.pick(c.InlineClassUnderlyingType, c.InlineClassUnderlyingTypeId)
}
func (tt *TypeTable) ArgumentType(a *proto.TypeArgument) (*proto.Type, error) {
	return tt.pick(a.Type, a.TypeId)
}
func (tt *TypeTable) FlexibleUpperBound(t *proto.Type) (*proto.Type, error) {
	return tt.pick(t.FlexibleUpperBound, t.FlexibleUpperBoundId)
}
func (tt *TypeTable) OuterType(t *proto.Type) (*proto.Type, error) {
	return tt.pick(t.OuterType, t.OuterTypeId)
}
func (tt *TypeTable) AbbreviatedType(t *proto.Type) (*proto.Type, error) {
	return tt.pick(t.AbbreviatedType, t.AbbreviatedTypeId)
}
func (tt *TypeTable) UpperBounds(dst []*proto.Type, p *proto.TypeParameter) ([]*proto.Type, error) {
	return tt.list(dst, p.UpperBound, p.UpperBoundId)
}
func (tt *TypeTable) FunctionReturnType(f *proto.Function) (*proto.Type, error) {
	return tt.required(f.ReturnType, f.ReturnTypeId, "returnType in ProtoBuf.Function")
}
func (tt *TypeTable) FunctionReceiverType(f *proto.Function) (*proto.Type, error) {
	return tt.pick(f.ReceiverType, f.ReceiverTypeId)
}
func (tt *TypeTable) FunctionContextReceiverTypes(dst []*proto.Type, f *proto.Function) ([]*proto.Type, error) {
	return tt.list(dst, f.ContextReceiverType, f.ContextReceiverTypeId)
}
func (tt *TypeTable) PropertyReturnType(p *proto.Property) (*proto.Type, error) {
	return tt.required(p.ReturnType, p.ReturnTypeId, "returnType in ProtoBuf.Property")
}
func (tt *TypeTable) PropertyReceiverType(p *proto.Property) (*proto.Type, error) {
	return tt.pick(p.ReceiverType, p.ReceiverTypeId)
}
func (tt *TypeTable) PropertyContextReceiverTypes(dst []*proto.Type, p *proto.Property) ([]*proto.Type, error) {
	return tt.list(dst, p.ContextReceiverType, p.ContextReceiverTypeId)
}
func (tt *TypeTable) ValueParameterType(v *proto.ValueParameter) (*proto.Type, error) {
	return tt.required(v.Type, v.TypeId, "type in ProtoBuf.ValueParameter")
}
func (tt *TypeTable) VarargElementType(v *proto.ValueParameter) (*proto.Type, error) {
	return tt.pick(v.VarargElementType, v.VarargElementTypeId)
}
func (tt *TypeTable) TypeAliasUnderlyingType(a *proto.TypeAlias) (*proto.Type, error) {
	return tt.required(a.UnderlyingType, a.UnderlyingTypeId, "underlyingType in ProtoBuf.TypeAlias")
}
func (tt *TypeTable) TypeAliasExpandedType(a *proto.TypeAlias) (*proto.Type, error) {
	return tt.required(a.ExpandedType, a.ExpandedTypeId, "expandedType in ProtoBuf.TypeAlias")
}
func (tt *TypeTable) ExpressionIsInstanceType(e *proto.Expression) (*proto.Type, error) {
	return tt.pick(e.IsInstanceType, e.IsInstanceTypeId)
}
