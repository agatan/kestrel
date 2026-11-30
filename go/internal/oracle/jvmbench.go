package oracle

import (
	"fmt"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/jvm/scan"
)

// JVMBenchResult is one timing of `bench jvm`: every pass opens each root, reads every .class
// file and decodes it completely (structure, signatures, Kotlin metadata with every name and
// type resolved). ResolvedNames is a checksum of the work done.
type JVMBenchResult struct {
	ClassFiles, ClassBytes, KotlinClasses uint64
	Iterations                            int
	NsPerIter                             int64
	BytesPerIter, AllocsPerIter           uint64
	ResolvedNames                         uint64
}

// MBPerSec is the throughput in uncompressed class megabytes (10^6 bytes) per second.
func (r JVMBenchResult) MBPerSec() float64 {
	return float64(r.ClassBytes) / (float64(r.NsPerIter) / 1e9) / 1e6
}

// RustJVMBench runs `ktrs-oracle bench jvm <iters> <roots>...`.
func RustJVMBench(oracle string, roots []string, iters int) (JVMBenchResult, error) {
	out, err := run(oracle, append([]string{"bench", "jvm", strconv.Itoa(iters)}, roots...)...)
	if err != nil {
		return JVMBenchResult{}, err
	}
	var r JVMBenchResult
	if _, err := fmt.Sscan(string(out), &r.ClassFiles, &r.ClassBytes, &r.KotlinClasses, &r.Iterations, &r.NsPerIter, &r.BytesPerIter, &r.AllocsPerIter, &r.ResolvedNames); err != nil {
		return JVMBenchResult{}, fmt.Errorf("ktrs-oracle bench jvm output %q: %w", out, err)
	}
	return r, nil
}

// GoJVMBench mirrors `ktrs-oracle bench jvm` on one goroutine, or with parallel on every core
// (the files of each root are shared out among GOMAXPROCS workers, each with its own inflate
// buffer). Like the Rust bench it uses the Rust oracle's compiler version, so the counts match.
func GoJVMBench(roots []string, iters int, parallel bool) (JVMBenchResult, error) {
	pass := func() (scan.Stats, error) {
		var total scan.Stats
		for _, path := range roots {
			root, err := classpath.OpenRoot(path, classpath.DefaultOptions())
			if err != nil {
				return total, err
			}
			var s scan.Stats
			if parallel {
				s, err = classesParallel(root)
			} else {
				s, _, err = classes(root, allFiles(root), nil)
			}
			if err != nil {
				return total, fmt.Errorf("%s: %w", path, err)
			}
			total.Add(s)
			if err := root.Close(); err != nil {
				return total, err
			}
		}
		return total, nil
	}
	stats, err := pass() // warm-up (page cache)
	if err != nil {
		return JVMBenchResult{}, err
	}
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		if _, err := pass(); err != nil {
			return JVMBenchResult{}, err
		}
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	return JVMBenchResult{
		ClassFiles: stats.ClassFiles, ClassBytes: stats.ClassBytes, KotlinClasses: stats.KotlinClasses,
		Iterations: iters, NsPerIter: elapsed.Nanoseconds() / int64(iters),
		BytesPerIter: (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters), AllocsPerIter: (m1.Mallocs - m0.Mallocs) / uint64(iters),
		ResolvedNames: stats.ResolvedNames,
	}, nil
}

func allFiles(root *classpath.Root) []string {
	var paths []string
	root.Files(func(p string) bool {
		if strings.HasSuffix(p, ".class") {
			paths = append(paths, p)
		}
		return true
	})
	return paths
}

func classes(root *classpath.Root, paths []string, buf []byte) (scan.Stats, []byte, error) {
	var s scan.Stats
	var sc scan.Scanner
	for _, p := range paths {
		data, ok, err := root.Read(p, buf)
		if err != nil {
			return s, buf, fmt.Errorf("%s: %w", p, err)
		}
		if !ok {
			return s, buf, fmt.Errorf("%s: listed file is not readable", p)
		}
		if root.Kind == classpath.JarRoot && cap(data) > cap(buf) {
			buf = data[:0]
		}
		s.ClassFiles++
		s.ClassBytes += uint64(len(data))
		if err := sc.Class(data, &s, metadata.RustOracle); err != nil {
			return s, buf, fmt.Errorf("%s: %w", p, err)
		}
	}
	return s, buf, nil
}

func classesParallel(root *classpath.Root) (scan.Stats, error) {
	paths := allFiles(root)
	const chunk = 64
	var (
		next  atomic.Int64
		wg    sync.WaitGroup
		mu    sync.Mutex
		total scan.Stats
		first error
	)
	for range runtime.GOMAXPROCS(0) {
		wg.Go(func() {
			var local scan.Stats
			var buf []byte
			for {
				i := int(next.Add(chunk) - chunk)
				if i >= len(paths) {
					break
				}
				s, b, err := classes(root, paths[i:min(i+chunk, len(paths))], buf)
				buf = b
				local.Add(s)
				if err != nil {
					mu.Lock()
					if first == nil {
						first = err
					}
					mu.Unlock()
					break
				}
			}
			mu.Lock()
			total.Add(local)
			mu.Unlock()
		})
	}
	wg.Wait()
	return total, first
}
