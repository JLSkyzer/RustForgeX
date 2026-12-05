package generator;

import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;

import jdk.internal.org.objectweb.asm.ClassWriter;
import jdk.internal.org.objectweb.asm.ConstantDynamic;
import jdk.internal.org.objectweb.asm.Handle;
import jdk.internal.org.objectweb.asm.MethodVisitor;
import jdk.internal.org.objectweb.asm.Opcodes;

/**
 * Ecrit {@code audit/Condy}, une classe a constantes dynamiques (`CONSTANT_Dynamic`) que
 * javac ne sait pas produire depuis une source Java, avec l'ASM interne du JDK. Charge
 * ensuite la classe ecrite et verifie que chaque methode execute bien l'amorcage.
 */
public final class CondyGenerator {

    private static final String OWNER = "audit/Condy";
    private static final String LOOKUP =
            "Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;";

    private CondyGenerator() {
    }

    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[0]);
        Path file = root.resolve(OWNER + ".class");
        Files.createDirectories(file.getParent());
        Files.write(file, generate());
        verify(root);
    }

    private static byte[] generate() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_MAXS);
        cw.visit(Opcodes.V17, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, OWNER, null,
                "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "runs", "I", null, null)
                .visitEnd();

        bootstrap(cw, "intValue", "I", "Ljava/lang/Class;");
        bootstrap(cw, "longValue", "J", "Ljava/lang/Class;");
        bootstrap(cw, "textValue", "Ljava/lang/String;", "Ljava/lang/Class;");

        constant(cw, "ldcInt", "I", "intValue", Opcodes.IRETURN);
        constant(cw, "ldcLong", "J", "longValue", Opcodes.LRETURN);
        constant(cw, "ldcText", "Ljava/lang/String;", "textValue", Opcodes.ARETURN);

        // Concatenation dont un argument statique est une constante dynamique : aucun
        // argument dynamique, un descripteur `()String`.
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "concat",
                "()Ljava/lang/String;", null, null);
        mv.visitCode();
        Handle factory = new Handle(Opcodes.H_INVOKESTATIC,
                "java/lang/invoke/StringConcatFactory", "makeConcatWithConstants",
                "(" + LOOKUP + "Ljava/lang/invoke/MethodType;Ljava/lang/String;"
                        + "[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;",
                false);
        mv.visitInvokeDynamicInsn("makeConcatWithConstants", "()Ljava/lang/String;", factory,
                "\u0002", dynamic("textValue", "Ljava/lang/String;"));
        mv.visitInsn(Opcodes.ARETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();

        cw.visitEnd();
        return cw.toByteArray();
    }

    private static ConstantDynamic dynamic(String bootstrap, String type) {
        Handle handle = new Handle(Opcodes.H_INVOKESTATIC, OWNER, bootstrap,
                "(" + LOOKUP + "Ljava/lang/Class;)" + type, false);
        return new ConstantDynamic(bootstrap, type, handle);
    }

    /** Amorcage a effet de bord : il compte ses executions dans {@code runs}. */
    private static void bootstrap(ClassWriter cw, String name, String type, String last) {
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, name,
                "(" + LOOKUP + last + ")" + type, null, null);
        mv.visitCode();
        mv.visitFieldInsn(Opcodes.GETSTATIC, OWNER, "runs", "I");
        mv.visitInsn(Opcodes.ICONST_1);
        mv.visitInsn(Opcodes.IADD);
        mv.visitFieldInsn(Opcodes.PUTSTATIC, OWNER, "runs", "I");
        switch (type) {
            case "I" -> {
                mv.visitInsn(Opcodes.ICONST_1);
                mv.visitInsn(Opcodes.IRETURN);
            }
            case "J" -> {
                mv.visitInsn(Opcodes.LCONST_1);
                mv.visitInsn(Opcodes.LRETURN);
            }
            default -> {
                mv.visitLdcInsn("c");
                mv.visitInsn(Opcodes.ARETURN);
            }
        }
        mv.visitMaxs(0, 0);
        mv.visitEnd();
    }

    private static void constant(ClassWriter cw, String name, String type, String bootstrap,
            int ret) {
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, name,
                "()" + type, null, null);
        mv.visitCode();
        mv.visitLdcInsn(dynamic(bootstrap, type));
        mv.visitInsn(ret);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
    }

    /** Une classe fraiche par methode : une constante resolue ne rejoue pas l'amorcage. */
    private static void verify(Path root) throws Exception {
        for (String name : new String[] {"ldcInt", "ldcLong", "ldcText", "concat"}) {
            try (URLClassLoader loader =
                    new URLClassLoader(new URL[] {root.toUri().toURL()}, null)) {
                Class<?> condy = loader.loadClass("audit.Condy");
                Method method = condy.getMethod(name);
                method.invoke(null);
                int runs = condy.getField("runs").getInt(null);
                if (runs != 1) {
                    throw new AssertionError(name + " : amorcage execute " + runs + " fois");
                }
                System.out.println(name + " : amorcage execute");
            }
        }
    }
}
