package java

import "fmt"

// MalformedSignatureError is a Signature attribute or descriptor that does not parse.
type MalformedSignatureError struct {
	Signature, Reason string
}

func (e *MalformedSignatureError) Error() string {
	return fmt.Sprintf("malformed signature %q: %s", e.Signature, e.Reason)
}

// InconsistentClassFileError is a class file whose parts disagree (an annotation on a missing
// parameter, a class file that disappeared).
type InconsistentClassFileError struct {
	Class, Reason string
}

func (e *InconsistentClassFileError) Error() string {
	return fmt.Sprintf("inconsistent class file %s: %s", e.Class, e.Reason)
}
