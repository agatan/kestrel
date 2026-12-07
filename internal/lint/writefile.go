package lint

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
)

// WriteCorrected replaces the contents of the file at path with data, for --fix and
// --auto-correct: a symbolic link is resolved and its target rewritten (the link stays), the
// target must be a regular file, and the new contents go to a temporary file in the target's
// directory that is renamed over it, so a failed write leaves the original file intact.
func WriteCorrected(path string, data []byte) error {
	target, err := filepath.EvalSymlinks(path)
	if err != nil {
		return err
	}
	info, err := os.Stat(target)
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() {
		return fmt.Errorf("%s: not a regular file, not rewritten", path)
	}
	f, err := os.CreateTemp(filepath.Dir(target), "."+filepath.Base(target)+".kestrel-*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	fail := func(err error) error { return errors.Join(err, os.Remove(tmp)) }
	if _, err := f.Write(data); err != nil {
		return fail(errors.Join(err, f.Close()))
	}
	if err := f.Chmod(info.Mode().Perm()); err != nil {
		return fail(errors.Join(err, f.Close()))
	}
	if err := f.Close(); err != nil {
		return fail(err)
	}
	if err := os.Rename(tmp, target); err != nil {
		return fail(err)
	}
	return nil
}
