// Generates the expectations of the everyday-error corpus (crates/ktrs_resolve/tests/everyday,
// see its README.md) with a released kotlinc; run through scripts/everyday_expectations.sh:
//
//   java EverydayKotlinc <corpus root> <kotlin-stdlib jar> <kotlin version> <baseline version> [filter]
//
// Every case (`<kind>/<name>.kt`, or a directory `<kind>/<name>/` of .kt/.java files; cases
// kotlinc must accept are under `<kind>/valid/`) is compiled as one module in this JVM against
// the standard library and the JDK. Its diagnostics are written next to it, sorted, one per line:
//
//   <severity>: [<file>:]<line>:<col> [FACTORY] <first line of the message>
//
// (`<file>:` only in directory cases). The baseline version writes `<name>.txt`; another version
// writes `<name>.<version>.txt` only for the cases whose output differs from `<name>.txt`.
// Fails when a case under `valid/` has an error, when another case has none, or when kotlinc
// prints something this program does not understand.
//
// With -Deveryday.classify=true (scripts/mutants.sh: cases of unknown validity) accepted and
// rejected cases are both fine, and a case kotlinc cannot handle gets no expectation file and is
// listed on stderr without failing the run.
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import java.util.regex.*;
import java.util.stream.*;

public class EverydayKotlinc {
    record Line(String file, int line, int column, String text) {}

    static final Pattern DIAGNOSTIC = Pattern.compile("^([ew]): file://(.+?):(\\d+):(\\d+) (\\[[A-Z0-9_]+\\] .*)$");

    public static void main(String[] args) throws Exception {
        System.setProperty("org.jetbrains.kotlin.cliMessageRenderer", "GradleStyle");
        Path root = Paths.get(args[0]).toRealPath();
        String stdlib = args[1];
        String version = args[2];
        String baseline = args[3];
        String filter = args.length > 4 ? args[4] : "";
        boolean classify = Boolean.getBoolean("everyday.classify");
        Path out = Files.createTempDirectory("everyday-kotlinc");
        List<String> problems = new ArrayList<>();
        int cases = 0, written = 0;
        for (Path source : cases(root)) {
            String id = root.relativize(source).toString().replaceFirst("\\.kt$", "");
            if (!id.contains(filter)) continue;
            cases++;
            boolean directory = Files.isDirectory(source);
            List<String> sources;
            if (directory) {
                try (Stream<Path> s = Files.list(source)) {
                    sources = s.map(Path::toString).filter(p -> p.endsWith(".kt") || p.endsWith(".java")).sorted().collect(Collectors.toList());
                }
            } else {
                sources = List.of(source.toString());
            }
            List<String> cmd = new ArrayList<>(List.of("-no-stdlib", "-no-reflect", "-Xrender-internal-diagnostic-names", "-classpath", stdlib, "-d", out.toString()));
            cmd.addAll(sources);
            ByteArrayOutputStream buffer = new ByteArrayOutputStream();
            Object exit;
            try (PrintStream ps = new PrintStream(buffer, true, "UTF-8")) {
                exit = new org.jetbrains.kotlin.cli.jvm.K2JVMCompiler().exec(ps, cmd.toArray(new String[0]));
            }
            List<Line> lines = new ArrayList<>();
            boolean errors = false;
            for (String raw : buffer.toString(StandardCharsets.UTF_8).split("\n")) {
                if (!raw.startsWith("e: ") && !raw.startsWith("w: ")) continue; // continuation of a multi-line message
                Matcher m = DIAGNOSTIC.matcher(raw);
                if (!m.matches()) {
                    problems.add(id + ": unexpected kotlinc output: " + raw);
                    continue;
                }
                boolean error = m.group(1).equals("e");
                errors |= error;
                String file = directory ? Paths.get(m.group(2)).getFileName() + ":" : "";
                int line = Integer.parseInt(m.group(3)), column = Integer.parseInt(m.group(4));
                lines.add(new Line(file, line, column, (error ? "error: " : "warning: ") + file + line + ":" + column + " " + m.group(5)));
            }
            String code = exit.toString();
            if (!code.equals(errors ? "COMPILATION_ERROR" : "OK")) {
                problems.add(id + ": kotlinc exit code " + code + " with" + (errors ? "" : "out") + " error lines:\n" + buffer.toString(StandardCharsets.UTF_8));
                continue;
            }
            boolean valid = id.contains("/valid/");
            if (!classify && valid && errors) problems.add(id + ": kotlinc " + version + " rejects a case under valid/");
            if (!classify && !valid && !errors) problems.add(id + ": kotlinc " + version + " accepts a case that is not under valid/");
            lines.sort(Comparator.comparing(Line::file).thenComparing(Line::line).thenComparing(Line::column).thenComparing(Line::text));
            String text = lines.stream().map(l -> l.text() + "\n").distinct().collect(Collectors.joining());
            Path base = root.resolve(id + ".txt");
            if (version.equals(baseline)) {
                if (!Files.exists(base) || !Files.readString(base).equals(text)) {
                    Files.writeString(base, text);
                    written++;
                }
            } else {
                Path keyed = root.resolve(id + "." + version + ".txt");
                if (!Files.exists(base)) {
                    problems.add(id + ": no baseline expectation (run kotlinc " + baseline + " first)");
                } else if (Files.readString(base).equals(text)) {
                    Files.deleteIfExists(keyed);
                } else if (!Files.exists(keyed) || !Files.readString(keyed).equals(text)) {
                    Files.writeString(keyed, text);
                    written++;
                }
            }
        }
        System.out.println("kotlinc " + version + ": " + cases + " cases, " + written + " expectation files written");
        if (!problems.isEmpty()) {
            problems.forEach(System.err::println);
            System.err.println(problems.size() + " problems");
            if (!classify) System.exit(1);
        }
    }

    // `<kind>/<name>.kt`, `<kind>/<name>/`, `<kind>/valid/<name>.kt`, `<kind>/valid/<name>/`, sorted.
    static List<Path> cases(Path root) throws IOException {
        List<Path> out = new ArrayList<>();
        for (Path kind : list(root)) {
            if (!Files.isDirectory(kind)) continue;
            for (Path p : list(kind)) {
                if (p.getFileName().toString().equals("valid")) {
                    for (Path v : list(p)) if (isCase(v)) out.add(v);
                } else if (isCase(p)) {
                    out.add(p);
                }
            }
        }
        return out;
    }

    static boolean isCase(Path p) {
        return Files.isDirectory(p) || p.toString().endsWith(".kt");
    }

    static List<Path> list(Path dir) throws IOException {
        try (Stream<Path> s = Files.list(dir)) {
            return s.sorted().collect(Collectors.toList());
        }
    }
}
