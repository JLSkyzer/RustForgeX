package dev.rustforgex.launch;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.objectweb.asm.Label;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.MethodNode;

/**
 * Borne haute de la taille d'une méthode sondée (ADR-106).
 *
 * <p>Composant : C-04. Au-delà de 8 000 octets HotSpot ne compile plus une méthode ;
 * au-delà de 65 535 sa classe ne se charge plus.
 */
class ProbeSizeTest {

    @Test
    @DisplayName("Une méthode que la sonde ferait dépasser 8 000 octets n'est pas sondée")
    void aMethodPushedOverTheLimitIsLeftAlone() {
        assertTrue(inject(method(7_900, 0)), "sous la limite, sondée");
        assertFalse(inject(method(7_990, 0)), "la sonde la ferait dépasser");
        assertFalse(inject(method(70_000, 0)), "déjà au-delà");
    }

    @Test
    @DisplayName("Chaque retour compte : il reçoit son propre appel de sortie")
    void everyReturnWeighsOnTheEstimate() {
        assertTrue(inject(method(7_000, 1)));
        assertFalse(inject(method(7_000, 120)), "120 retours ajoutent plus de 900 octets");
    }

    private static boolean inject(MethodNode method) {
        ClassNode owner = new ClassNode();
        owner.name = "org/example/Big";
        return ProbeInjector.inject(owner, method, 40_000);
    }

    /** {@code nops} instructions d'un octet, {@code extraReturns} retours et un dernier. */
    private static MethodNode method(int nops, int extraReturns) {
        MethodNode method = new MethodNode(Opcodes.ASM9,
                Opcodes.ACC_STATIC, "big", "()V", null, null);
        method.visitCode();
        for (int i = 0; i < extraReturns; i++) {
            Label next = new Label();
            method.visitInsn(Opcodes.ICONST_0);
            method.visitJumpInsn(Opcodes.IFEQ, next);
            method.visitInsn(Opcodes.RETURN);
            method.visitLabel(next);
        }
        for (int i = 0; i < nops - extraReturns * 5; i++) {
            method.visitInsn(Opcodes.NOP);
        }
        method.visitInsn(Opcodes.RETURN);
        method.visitMaxs(1, 0);
        method.visitEnd();
        return method;
    }
}
