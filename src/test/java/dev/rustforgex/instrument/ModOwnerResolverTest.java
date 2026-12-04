package dev.rustforgex.instrument;

import dev.rustforgex.forge.ModSource;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * Attribution d'une classe à son mod (C-04, DM-01), vérifiée sans Forge : la liste des mods
 * vient d'une {@link ModSource}.
 */
class ModOwnerResolverTest {

    private static ModSource.RawMod mod(String id, String... packages) {
        return new ModSource.RawMod(id, "1", null, null, Set.of(packages));
    }

    @Test
    @DisplayName("une classe revient au mod qui déclare son paquet, ou le plus long préfixe")
    void resolvesByPackageAndLongestPrefix() {
        ModOwnerResolver resolver = new ModOwnerResolver(
                () -> List.of(mod("alpha", "a.b"), mod("beta", "a.b.c")));

        assertEquals("alpha", resolver.ownerOf("a/b/Thing"));
        assertEquals("beta", resolver.ownerOf("a/b/c/Thing"));
        assertEquals("beta", resolver.ownerOf("a/b/c/d/Deep"));
        assertEquals(ModOwnerResolver.UNKNOWN, resolver.ownerOf("z/Thing"));
        assertEquals(ModOwnerResolver.UNKNOWN, resolver.ownerOf("NoPackage"));
    }

    @Test
    @DisplayName("un paquet revendiqué deux fois reste au premier déclarant")
    void theFirstDeclarationWins() {
        ModOwnerResolver resolver = new ModOwnerResolver(
                () -> List.of(mod("alpha", "a.b"), mod("beta", "a.b")));

        assertEquals("alpha", resolver.ownerOf("a/b/Thing"));
    }

    @Test
    @DisplayName("un inventaire encore vide n'est pas retenu : la table est rebâtie ensuite")
    void anEmptyInventoryIsNotKept() {
        List<ModSource.RawMod> mods = new ArrayList<>();
        ModOwnerResolver resolver = new ModOwnerResolver(() -> List.copyOf(mods));
        assertEquals(ModOwnerResolver.UNKNOWN, resolver.ownerOf("a/b/Thing"));

        mods.add(mod("alpha", "a.b"));

        assertEquals("alpha", resolver.ownerOf("a/b/Thing"));
        assertEquals(1, resolver.knownPackages());
    }
}
