# ARCHITECTURE

Couches, composants et flux de RUSTFORGE-X.
Référence normative : cahier des charges, PARTIE 3. Ce document décrit **ce qui
existe**, pas la cible complète : la cible est dans la spécification.

## Principe directeur

Java reste l'état autoritatif. RUSTFORGE-X observe, analyse, et ne déporte du travail
vers du code natif que lorsque la correction de cette transformation est prouvée.
Quand la preuve manque, il ne fait rien. C'est la règle qui décide de tous les
arbitrages de ce document.

## Couches

```text
┌──────────────────────────────────────────────────────────┐
│  ModLauncher                                             │
│    JAR de lancement : dev.rustforgex.launch   C-04       │
│    (ITransformer, pose les sondes au chargement, ADR-019)│
├──────────────────────────────────────────────────────────┤
│  Forge / Minecraft                                       │
└──────────────────────────┬───────────────────────────────┘
                           │  événements, ticks, commandes
┌──────────────────────────▼───────────────────────────────┐
│  Java — dev.rustforgex                                   │
│    forge/       C-01 C-06 C-41  ancrage, événements, mods│
│    bootstrap/   C-02 C-03 C-45  démarrage, natif         │
│    instrument/  C-04 C-05       sondes, échantillonnage  │
│    analysis/    C-07            classes et bytecode      │
│    db/          C-09            liaison à la base        │
│    sched/       C-17            relevé de charge externe │
│    config/      C-37            configuration            │
│    command/     C-38 C-43       /rfx                     │
│    telemetry/   C-34            métriques et rapports    │
│    diag/        C-35            codes d'erreur, incidents│
│    bridge/      IF-01           déclaration de l'ABI     │
│    bench/       C-36            mesures et essais        │
└──────────────────────────┬───────────────────────────────┘
                           │  JNI + DirectByteBuffer (ADR-004)
┌──────────────────────────▼───────────────────────────────┐
│  Rust — crates/                                          │
│    rfx-ffi        IF-01  points d'entrée, panics         │
│    rfx-core       C-27 C-45  runtime, tick, sonde        │
│    rfx-profiler   C-05   agrégation, chaleur             │
│    rfx-cache      C-09 C-32 C-48  base, persistance      │
│    rfx-analyzer   C-07 C-08 C-10 à C-13  analyse         │
│    rfx-bytecode          lecture des .class              │
│    rfx-decision   C-14 C-15 C-33 C-43  décisions         │
│    rfx-taskgraph  C-16   graphe de tâches                │
│    rfx-scheduler  C-17 C-18  vol de travail              │
│    rfx-memory     C-31   budget natif, tampons           │
│    rfx-model      DM-xx  modèle canonique, CBOR          │
│                                                          │
│    Écrits, appelés par personne (M4) :                   │
│    rfx-exec       C-19 C-21 C-22 C-23 C-25               │
│    rfx-validate   C-24 C-26, déterminisme (C-13)         │
│    rfx-kernels    noyaux écrits à la main (ADR-081)      │
│    rfx-bench      C-36   hors de la bibliothèque         │
└──────────────────────────────────────────────────────────┘
```

Le sens des dépendances est strict (INV-13) : `rfx-ffi` → `rfx-core` → composants →
`rfx-model`, jamais l'inverse. `rfx-core` ne connaît ni Java, ni la JVM : toute la
frontière est contenue dans `rfx-ffi`. `rfx-exec`, `rfx-validate` et `rfx-kernels` ne sont
liés par aucun autre composant du produit.

## Flux

```text
chargement d'une classe ──▶ sonde posée (JAR de lancement)
exécution ──▶ tampons de sonde par fil ──▶ vidés à la clôture du tick ──▶ profileur
profileur ──▶ unités les plus coûteuses ──▶ analyse (fil à part, bytecode à la demande)
analyse ──▶ descripteur ──▶ risque, compatibilité ──▶ décision ──▶ /rfx why
descripteurs ──▶ workload.db (écrite hors du tick, relue au lancement)
```

**La chaîne s'arrête à la décision** : aucune n'est appliquée au jeu.

## Frontière Java ↔ natif

**Décision fondatrice (ADR-004)** : JNI classique, avec `DirectByteBuffer` comme mode
de transfert. Panama n'est pas stable sur Java 17 ; JNA et JNR ajouteraient un surcoût
et une dépendance.

**Règle de conception (R-700)** : la frontière se franchit **par lot et par tick**,
jamais par élément. Mille appels JNI sont remplacés par un appel portant un tampon de
mille éléments. Le budget cible est inférieur à 50 traversées par tick en régime
établi, quelle que soit la charge.

L'ABI est en C pur, versionnée indépendamment du produit :

- toute fonction renvoie un `i32` : `0` pour un succès, la valeur **négative** d'un
  code de l'annexe A.2 sinon ;
- aucune structure `repr(Rust)` ne traverse : uniquement des entiers et des tampons
  CBOR à schéma versionné ;
- `rfx_abi_version()` est appelée avant toute autre fonction ; un écart de version
  interdit tout autre appel ;
- **chaque** point d'entrée est enveloppé dans `catch_unwind` : aucune panic Rust ne
  peut atteindre la JVM.

Le module `jni_bridge` n'implémente rien : il traduit les types JNI vers cette ABI, qui
reste la seule implémentation. La validation des handles et la capture des panics ne
sont donc écrites qu'une fois.

### Handles

Le handle remis à Java est un entier opaque, jamais un pointeur. Il porte un motif de
poids fort et un numéro de génération : un entier arbitraire ne peut pas passer pour
un handle, et un handle libéré n'est jamais revalidé, même après une réinitialisation.

## Séquence de démarrage

```text
INIT ──▶ PROBE ──▶ LOAD_NATIVE ──▶ HANDSHAKE ──▶ CONFIGURE ──▶ READY
  │        │            │              │             │
  │        │            │              │             └─▶ DEGRADED  (init refusée)
  │        │            │              └───────────────▶ DISABLED  (ABI incompatible)
  │        │            └──────────────────────────────▶ DEGRADED  (natif absent)
  │        │                                             DISABLED  (binaire altéré)
  │        └───────────────────────────────────────────▶ DEGRADED  (plateforme inconnue)
  └────────────────────────────────────────────────────▶ DISABLED  (enabled = false)
```

`DEGRADED` et `DISABLED` ne sont pas des pannes : ce sont des états de fonctionnement
normal dans lesquels le jeu tourne exactement comme sans le mod. Aucune exception ne
remonte jusqu'à Forge — un mod d'optimisation qui empêche le jeu de démarrer est pire
que pas de mod du tout.

## Chargement du binaire natif

```text
lire  /natives/<os>-<arch>/<lib>.sha256        (condensé attendu)
lire  /natives/<os>-<arch>/<lib>               (binaire embarqué)
vérifier le condensé  ─── écart ──▶  refus, DISABLED, E-1003
extraire vers <gameDir>/rustforgex/native/<condensé>/<lib>
   ├── déjà présent et conforme ──▶ réutilisé tel quel
   └── sinon : fichier temporaire, revérification, renommage atomique
System.load(...)
```

Le chemin est versionné par le condensé : plusieurs versions coexistent sans conflit,
et un binaire modifié ne peut pas écraser un binaire vérifié. Si la racine de jeu
refuse l'écriture, le répertoire temporaire de la JVM est tenté avant d'échouer.

## Mesure du matériel

La sonde ne devine rien. Ce qu'une plateforme ne permet pas de mesurer reste à zéro,
et la couverture de sonde le déclare explicitement, pour qu'aucun consommateur ne
puisse confondre une mesure et une valeur par défaut.

Deux coûts ne sont pas mesurables depuis le natif, car ils incluent le trajet
aller-retour depuis la JVM : le coût d'un appel minimal, mesuré sur 10 000 appels
après chauffe, et le débit de transfert, mesuré sur 1 Kio, 64 Kio et 1 Mio. Java les
mesure et les publie dans la classe matérielle.

Le hachage de classe matérielle porte sur des **paliers**, pas sur des valeurs
exactes : deux machines semblables produisent le même hachage, ce qui rendra les
caches partageables sans jamais identifier une machine.

## Ce qui n'existe pas encore

- les applicateurs Java et toute transformation du jeu : la première attend l'accord de
  Killian (T-316) ;
- RF-IR et le backend compilé (ADR-008, ADR-009), l'apprentissage (C-44), le SDK (C-39),
  le tableau de bord (C-46) ;
- l'interface `PlatformAdapter` (IF-10, ADR-001).

L'état composant par composant est tenu dans `tasks/todo.md`.

## Décisions d'architecture

Les décisions structurantes sont dans `docs/decisions/`, une par fichier : `ADR-001` à
`ADR-012` sont celles du cahier des charges, les suivantes sont prises en cours de
réalisation.
