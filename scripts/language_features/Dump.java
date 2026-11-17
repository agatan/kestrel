import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeSet;

import org.jetbrains.kotlin.cli.common.arguments.Argument;
import org.jetbrains.kotlin.cli.common.arguments.CommonCompilerArgumentsConfigurator;
import org.jetbrains.kotlin.cli.common.arguments.CommonCompilerArgumentsConfiguratorKt;
import org.jetbrains.kotlin.cli.common.arguments.K2JVMCompilerArguments;
import org.jetbrains.kotlin.cli.common.arguments.ParseCommandLineArgumentsKt;
import org.jetbrains.kotlin.diagnostics.KtDiagnosticFactoryForDeprecation;
import org.jetbrains.kotlin.config.ApiVersion;
import org.jetbrains.kotlin.config.LanguageFeature;
import org.jetbrains.kotlin.config.LanguageVersion;
import org.jetbrains.kotlin.config.LanguageVersionSettings;

/** Prints the language feature facts of the kotlinc on the classpath (see dump.sh). */
public class Dump {
    public static void main(String[] argv) throws ReflectiveOperationException, java.io.IOException {
        LanguageVersion[] versions = LanguageVersion.values();
        System.out.println("version\tlatest_stable\t" + LanguageVersion.LATEST_STABLE.getVersionString());
        System.out.println("version\tlast\t" + versions[versions.length - 1].getVersionString());
        System.out.println("api\tlatest_stable\t" + ApiVersion.LATEST_STABLE.getVersionString());
        for (LanguageFeature f : LanguageFeature.values()) {
            LanguageVersion since = f.getSinceVersion();
            System.out.println(String.join("\t", "feature", f.name(),
                since == null ? "null" : since.getVersionString(),
                f.getSinceApiVersion().getVersionString(),
                bit(f.getEnabledInLatestLVTests()), bit(f.getTestOnly()), bit(f.getActuallyEnabledInProgressiveMode())));
        }
        TreeSet<String> flags = new TreeSet<>();
        for (Class<?> c = K2JVMCompilerArguments.class; c != null; c = c.getSuperclass()) {
            for (Field field : c.getDeclaredFields()) {
                Argument a = field.getAnnotation(Argument.class);
                if (a != null && field.getType() == boolean.class && a.value().startsWith("-X")) flags.add(a.value());
            }
        }
        flags.add("-progressive");
        for (String v : new String[] {"first-only", "first-only-warn", "param-property"}) flags.add("-Xannotation-default-target=" + v);
        for (String flag : flags) dumpFlag(flag);
        dumpDeprecations(org.jetbrains.kotlin.fir.analysis.diagnostics.FirErrors.class);
        dumpDeprecations(org.jetbrains.kotlin.fir.analysis.diagnostics.jvm.FirJvmErrors.class);
        dumpUses();
    }

    /**
     * For each feature, the compiler classes that reference it (their constant pool names the
     * `LanguageFeature` class and the entry), outer class names only, without the
     * `org/jetbrains/kotlin/` prefix; the enum itself and the compiler arguments are left out.
     */
    private static void dumpUses() throws java.io.IOException {
        java.util.Set<String> names = new java.util.HashSet<>();
        for (LanguageFeature f : LanguageFeature.values()) names.add(f.name());
        Map<String, TreeSet<String>> uses = new java.util.TreeMap<>();
        String jar = LanguageFeature.class.getProtectionDomain().getCodeSource().getLocation().getPath();
        try (java.util.jar.JarFile file = new java.util.jar.JarFile(jar)) {
            for (java.util.jar.JarEntry entry : java.util.Collections.list(file.entries())) {
                String path = entry.getName();
                if (!path.endsWith(".class") || !path.startsWith("org/jetbrains/kotlin/")) continue;
                if (path.startsWith("org/jetbrains/kotlin/config/") || path.startsWith("org/jetbrains/kotlin/cli/common/arguments/")) continue;
                java.util.List<String> utf8 = constantPoolStrings(file.getInputStream(entry).readAllBytes());
                if (!utf8.contains("org/jetbrains/kotlin/config/LanguageFeature")) continue;
                String owner = path.substring("org/jetbrains/kotlin/".length(), path.length() - ".class".length());
                int dollar = owner.indexOf('$');
                if (dollar >= 0) owner = owner.substring(0, dollar);
                for (String s : utf8) {
                    if (names.contains(s)) uses.computeIfAbsent(s, k -> new TreeSet<>()).add(owner);
                }
            }
        }
        for (Map.Entry<String, TreeSet<String>> e : uses.entrySet()) {
            System.out.println("uses\t" + e.getKey() + "\t" + String.join(" ", e.getValue()));
        }
    }

    private static java.util.List<String> constantPoolStrings(byte[] bytes) throws java.io.IOException {
        java.io.DataInputStream in = new java.io.DataInputStream(new java.io.ByteArrayInputStream(bytes));
        in.skipBytes(8);
        int count = in.readUnsignedShort();
        java.util.List<String> out = new ArrayList<>();
        for (int i = 1; i < count; i++) {
            int tag = in.readUnsignedByte();
            switch (tag) {
                case 1 -> out.add(in.readUTF());
                case 7, 8, 16, 19, 20 -> in.skipBytes(2);
                case 15 -> in.skipBytes(3);
                case 3, 4, 9, 10, 11, 12, 17, 18 -> in.skipBytes(4);
                case 5, 6 -> { in.skipBytes(8); i++; }
                default -> throw new java.io.IOException("constant pool tag " + tag);
            }
        }
        return out;
    }

    /** `KtDiagnosticFactoryForDeprecation` entries: the `_WARNING`/`_ERROR` base and its feature. */
    private static void dumpDeprecations(Class<?> container) throws ReflectiveOperationException {
        for (Field field : container.getDeclaredFields()) {
            if (!KtDiagnosticFactoryForDeprecation.class.isAssignableFrom(field.getType())) continue;
            field.setAccessible(true);
            KtDiagnosticFactoryForDeprecation<?> f = (KtDiagnosticFactoryForDeprecation<?>) field.get(null);
            System.out.println("deprecation\t" + f.getName() + "\t" + f.getDeprecatingFeature().name());
        }
    }

    private static void dumpFlag(String flag) {
        K2JVMCompilerArguments arguments = new K2JVMCompilerArguments();
        ParseCommandLineArgumentsKt.parseCommandLineArguments(List.of(flag), arguments, false);
        LanguageVersionSettings settings = CommonCompilerArgumentsConfiguratorKt.toLanguageVersionSettings(
            arguments, CommonCompilerArgumentsConfigurator.Reporter.DoNothing.INSTANCE);
        List<String> toggles = new ArrayList<>();
        for (Map.Entry<LanguageFeature, LanguageFeature.State> e : settings.getCustomizedLanguageFeatures().entrySet()) {
            toggles.add((e.getValue() == LanguageFeature.State.ENABLED ? "+" : "-") + e.getKey().name());
        }
        if (toggles.isEmpty()) return;
        toggles.sort(null);
        System.out.println("flag\t" + flag + "\t" + String.join(" ", toggles));
    }

    private static String bit(boolean b) {
        return b ? "1" : "0";
    }
}
