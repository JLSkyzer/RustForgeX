package dev.rustforgex.snapshot;

/**
 * Issue d'une capture. Tout ce qui n'est pas {@link #OK} laisse la destination intacte :
 * l'appelant replie le travail sur Java pour ce tick, sans attendre (R-443).
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}.
 */
public enum CaptureStatus {
    /** La capture est écrite ; la position de la destination a avancé. */
    OK,
    /** La place restante de la destination ne suffit pas (R-443). */
    BUDGET_EXCEEDED,
    /** Un chunk ou une entité demandée n'est pas là : jamais de capture partielle (FM-27). */
    REGION_NOT_LOADED,
    /** Rien n'est demandé : il n'existe pas de capture globale. */
    UNBOUNDED_REGION,
    /** La boîte ou le contenu dépasse ce que le type permet. */
    TOO_LARGE,
    /** La boîte sort des limites du monde. */
    OUT_OF_WORLD,
    /** L'appel ne vient pas du fil propriétaire du monde : rien n'est lu. */
    OFF_THREAD
}
