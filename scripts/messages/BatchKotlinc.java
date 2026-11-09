// Runs the K2JVMCompiler of one JVM over many case directories (scripts/messages/
// compare_conformance.sh): for every directory argument, compiles its .kt/.java files with the
// standard library and writes the diagnostics, rendered as Gradle does, to kotlinc.txt in it.
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.stream.*;

public class BatchKotlinc {
    public static void main(String[] args) throws Exception {
        System.setProperty("org.jetbrains.kotlin.cliMessageRenderer", "GradleStyle");
        String stdlib = args[0];
        Path out = Files.createTempDirectory("batch-kotlinc");
        for (int i = 1; i < args.length; i++) {
            Path dir = Paths.get(args[i]);
            List<String> sources;
            try (Stream<Path> s = Files.list(dir)) {
                sources = s.map(Path::toString).filter(p -> p.endsWith(".kt") || p.endsWith(".java")).sorted().collect(Collectors.toList());
            }
            List<String> cmd = new ArrayList<>(List.of("-no-stdlib", "-no-reflect", "-Xreport-all-warnings", "-classpath", stdlib, "-d", out.toString()));
            cmd.addAll(sources);
            ByteArrayOutputStream buffer = new ByteArrayOutputStream();
            try (PrintStream ps = new PrintStream(buffer, true, "UTF-8")) {
                new org.jetbrains.kotlin.cli.jvm.K2JVMCompiler().exec(ps, cmd.toArray(new String[0]));
            }
            Files.write(dir.resolve("kotlinc.txt"), buffer.toByteArray());
        }
    }
}
