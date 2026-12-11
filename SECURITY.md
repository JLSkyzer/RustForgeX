# SECURITY

Modèle de menace, code `unsafe`, dépendances et signalement.
Référence : cahier des charges, PARTIE 19.

## Ce que RUSTFORGE-X ne fait jamais

- **Aucun accès réseau.** RUSTFORGE-X n'ouvre aucune connexion, n'émet aucune requête,
  ne contacte aucun service. Ni télémétrie, ni vérification de mise à jour, ni
  rapport d'erreur distant (INV-15, ADR-012). Ce qui est mesuré sur votre machine
  reste sur votre machine.
- **Aucune donnée personnelle collectée.** Le hachage de classe matérielle
  (`class_hash`) est calculé sur des **paliers** — palier de cœurs, présence d'AVX2,
  palier de mémoire — précisément pour que deux machines semblables produisent la même
  valeur. Il identifie une classe de matériel, jamais une machine ni un utilisateur.
- **Aucune redistribution.** Le JAR ne contient ni Minecraft, ni Forge, ni aucun mod
  ou asset tiers. Le job de vérification d'artefact échoue si une entrée inattendue
  apparaît dans l'archive.

## Surface d'attaque

| Surface | Traitement |
|---|---|
| Fichier de configuration | valeurs validées contre un schéma typé et borné ; une valeur invalide est rejetée et remplacée par le défaut |
| Binaire natif embarqué | condensé SHA-256 vérifié **avant** tout chargement ; un binaire substitué est refusé et le runtime passe en `DISABLED` |
| Données franchissant la frontière FFI | pointeurs nuls, longueurs aberrantes et handles inconnus rejetés avant tout usage ; les tampons sont bornés |
| Cache de la hiérarchie (`cache/hierarchy.bin`) | lu sous une taille bornée ; repris seulement si sa somme SHA-256 et l'empreinte de tout le contenu chargé concordent (ADR-100). La somme détecte un fichier abîmé, elle n'authentifie rien : qui peut écrire dans le répertoire du jeu peut déjà remplacer un mod. Même contrôle pour le point de reprise `cache/hierarchy.bin.part` (ADR-111) |
| Panics du code natif | capturées à chaque point d'entrée, comptées, et le runtime s'arrête de lui-même au-delà de 10 panics en 60 secondes |

### Vérification du binaire natif

Chaque binaire empaqueté est accompagné de son condensé SHA-256, produit au build.
Au démarrage, C-03 relit le binaire embarqué, recalcule son condensé et refuse de
charger quoi que ce soit en cas d'écart (R-300, `E-1003`). Le fichier est ensuite
extrait dans un chemin **versionné par ce condensé**, si bien qu'un binaire modifié ne
peut jamais écraser un binaire vérifié.

Vous pouvez vérifier vous-même le contenu d'un JAR :

```bash
unzip -p rustforgex-<version>.jar natives/windows-x86_64/rfx_native.dll.sha256
unzip -p rustforgex-<version>.jar natives/windows-x86_64/rfx_native.dll | sha256sum
```

Les deux valeurs doivent coïncider.

## Code `unsafe`

Le code Rust est écrit en `unsafe` uniquement là où la tâche l'impose, et chaque bloc
porte sa justification dans le code même :

| Emplacement | Raison | Portée |
|---|---|---|
| `crates/rfx-ffi` | ce crate **est** la frontière : il reçoit des pointeurs de la JVM | chaque fonction documente ses préconditions ; toutes valident leurs arguments avant usage |
| `crates/rfx-core/src/hw/windows.rs` | deux appels Win32 pour la topologie processeur et la mémoire | aucun pointeur ne survit à l'appel ; structures `#[repr(C)]` d'entiers ; un échec renvoie une sonde vide |
| `crates/rfx-core/src/hw/thread_clock.rs` | temps processeur du fil appelant (`QueryThreadCycleTime` sous Windows, `clock_gettime` sous Linux 64 bits) | n'écrit que dans une variable locale ; un refus du système ne produit aucune mesure |

Partout ailleurs, `unsafe` est interdit par configuration du crate
(`unsafe_code = "deny"` ou `"forbid"`), donc refusé à la compilation.
`crates/rfx-core/src/hw/linux.rs` n'en contient aucun : tout provient de `/proc` et
`/sys` en lecture seule.

### Un accès interne côté Java

`analysis/BackingFiles.java` lit par `sun.misc.Unsafe`, **en lecture seule**, le champ privé
qui liste les fichiers d'un module servi par securejarhandler : aucune API publique ne les
donne tous, et sans eux l'empreinte du cache serait incomplète (ADR-100, accord du
mainteneur). Si ce détail change, le cache n'est plus utilisé et les classes sont relues. Aucun
autre fichier Java n'emploie `Unsafe`.

## Dépendances (SBOM)

Le projet limite volontairement ses dépendances. À ce jalon :

| Dépendance directe | Rôle | Licence |
|---|---|---|
| `serde` | dérivation de sérialisation | MIT ou Apache-2.0 |
| `ciborium` | encodage CBOR côté natif | Apache-2.0 |
| `jni` | types et conventions d'appel JNI | MIT ou Apache-2.0 |
| `xxhash-rust` | hachage des identifiants d'unités de travail ; somme de contrôle de `workload.db` (ADR-048) | BSL-1.0 |
| `bumpalo` | arène des tâches de l'ordonnanceur ; seules ses allocations faillibles sont utilisées (ADR-047) | MIT ou Apache-2.0 |
| `crossbeam-deque` | files à vol de travail de l'ordonnanceur (ADR-044)  ; entraîne `crossbeam-epoch` et `crossbeam-utils` | MIT ou Apache-2.0 |

Ces dépendances en entraînent d'autres, transitives. La liste **complète** de ce que
la bibliothèque native embarque, avec la licence de chaque composant, est tenue dans
[`NOTICE`](NOTICE) ; elle se régénère par `cargo tree -p rfx-ffi -e normal,no-proc-macro`, et
`./gradlew artifactVerify` échoue si un composant n'y figure pas. Toutes
sont sous licence permissive compatible avec Apache 2.0 (MIT, Apache-2.0, BSL-1.0,
BSD-2-Clause, Unlicense). Cette table ne nommait que trois dépendances quand la
bibliothèque en embarquait une vingtaine, dont `xxhash-rust`, absente.

Côté Java, **aucune dépendance d'exécution** n'est ajoutée au JAR : l'encodage CBOR et
la lecture du fichier de configuration sont écrits dans le projet, restreints au
strict nécessaire. Les tests utilisent JUnit 5 et ASM ; les micro-mesures (`./gradlew jmh`, ADR-092) utilisent JMH
1.37 (GPL v2 avec exception Classpath) et ses dépendances `jopt-simple` (MIT) et
`commons-math3` (Apache 2.0). Aucune n'est embarquée dans un artefact.

L'outil hors ligne `rfx-cli` (ADR-094), qui n'entre dans aucun artefact du mod, lit les
résultats de benchmarks avec `serde_json` (MIT ou Apache-2.0), comme `rfx-bench`.

La sonde matérielle n'utilise aucune bibliothèque tierce : elle appelle directement le
système, ce qui évite d'ajouter du code non audité au chemin de démarrage.

## Confinement des pannes

Un défaut de RUSTFORGE-X ne doit jamais empêcher de jouer :

- toute exception au démarrage conduit à `DEGRADED` — le jeu tourne exactement comme
  sans le mod, sans instrumentation ni thread supplémentaire ;
- toute exception dans une accroche Forge est capturée et comptée ; l'accroche est
  désactivée après cinq échecs ;
- aucune panic Rust ne peut atteindre la JVM : le binaire est compilé avec
  `panic = "unwind"` et chaque point d'entrée est enveloppé dans `catch_unwind`. Ce
  comportement est vérifié par un test qui provoque une vraie panic à travers la
  frontière et constate qu'elle en ressort sous forme de code d'erreur.

Retirer le JAR du dossier `mods` rétablit à l'identique le comportement d'origine :
RUSTFORGE-X n'écrit rien dans les sauvegardes.

## Signaler une vulnérabilité

Ouvrez un signalement privé auprès du mainteneur du dépôt plutôt qu'un ticket public,
en décrivant l'impact et les étapes de reproduction. Ce projet n'ayant pas encore
publié de version, il n'existe pas de politique de rétroportage ; les correctifs sont
intégrés à la branche de développement.
