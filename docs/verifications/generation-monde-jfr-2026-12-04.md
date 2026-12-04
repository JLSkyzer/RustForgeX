# Génération de monde : où va le processeur, et un premier noyau candidat

- **Date** : 2026-12-04, nuit
- **But** : décision de Killian sur T-316 (« pas encore ») : chercher par la mesure, sans rien
  transformer, un noyau qui rapporte.
- **Rien n'est activé.** Aucun noyau n'est appelé par le jeu.

## Essai en jeu (Flight Recorder)

Instance Skyzer Adventure V2, **RUSTFORGE-X désactivé par configuration**
(`-Drustforgex.general.enabled=false`, confirmé au journal), génération par 30 sauts de chunk :

```
python tools/essai-client/lancer_essai.py essai --sans-chantier --chauffe 45 --profil 180 --jfr \
    --prop rustforgex.general.enabled=false
java tools/essai-client/AnalyserJfr.java <résultats>/essai.jfr
```

Essai de 02:39, avec `zfastnoise` : 52 083 échantillons Java, dont 13 767 « de génération »
(pile passant par `levelgen` ou `ChunkStatus`), 99,6 % sur les fils `Worker-Main`.

| Famille (première classe reconnue depuis la feuille) | Part des échantillons de génération |
|---|---|
| aquifères | 15,5 % |
| bruit (`levelgen.synth`) | 15,2 % |
| éléments (features) | 12,6 % |
| interpolation (`NoiseChunk`) | 11,8 % |
| stockage des chunks | 11,7 % |
| biomes | 11,2 % |
| règles de surface | 5,9 % |
| fonctions de densité | 5,5 % |
| autre `levelgen` | 4,8 % |
| structures | 4,0 % |
| creusement, `zfastnoise`, lumière | 1,7 % |

Parts **inclusives** (la pile traverse la classe) : `NoiseChunk` 46,9 % (dont les aquifères),
`Aquifer` 19,2 %, bruit 15,2 %, `Climate$RTree` (recherche du biome) **9,3 %**.

**Limites** : un seul essai ; Flight Recorder échantillonne les fils Java (pas le natif) par
roulement, les parts sont des estimations ; elles portent sur le processeur des fils de
génération, pas sur le tick, et ne disent rien du temps perçu par un joueur.

### Second essai, sans `zfastnoise`

Essai de 02:48 (jeu lancé à 03:13), même commande avec `--retirer "zfastnoise*.jar"` :
47 124 échantillons Java, dont 12 535 de génération.

| Part inclusive des échantillons de génération | avec `zfastnoise` | sans |
|---|---|---|
| `NoiseChunk` | 46,9 % | 47,7 % |
| `Aquifer` | 19,2 % | 19,4 % |
| bruit (`levelgen.synth`) | 15,2 % | 16,0 % |
| paquet `biome` | 14,5 % | 13,6 % |
| `Climate$RTree` | 9,3 % | 8,8 % |

La répartition change peu (un essai de chaque : les écarts d'un point ne se lisent pas). Sans
`zfastnoise`, la boucle qui demande les biomes d'une section est celle du jeu
(`LevelChunkSection#m_280631_`, 9,9 des 13,6 points du paquet `biome`). Les nombres
d'échantillons des deux essais ne mesurent pas une vitesse de génération.

## La recherche de biome (`Climate$RTree.search`)

Candidate retenue pour la mesure : calcul entier pur (donc comparable au bit près), arbre figé
après construction, peu de données par requête. Le noyau `rfx_kernels::climate_tree` (maturité
`EXPERIMENTAL`) rend les mêmes feuilles que le jeu sur les 4 000 requêtes d'un arbre construit
par le jeu à partir de boîtes tirées au sort (`cargo test -p rfx-kernels`). La recherche du jeu
part de la dernière feuille trouvée par le fil, qui gagne les égalités : cet état est explicite
dans le noyau, et 273 réponses de la référence en dépendent hors requêtes extrêmes.

Mutants injectés : 7 sur le jeu de référence final, 6 tués. Le survivant (soustraction
saturante au lieu de débordante sur la borne basse) ne se distingue que pour des coordonnées
proches de `Long.MIN_VALUE` et des écarts d'une unité.

### Coût par requête, hors jeu

Arbre de la table de biomes du jeu (7 593 points, 9 112 nœuds), 100 000 requêtes en marche
régulière **synthétique**, 15 passes chaudes après 10 de chauffe, Ryzen 7 5800X **partagé avec
d'autres sessions** (un lancement de tests tournait). Médianes de trois lancements, en
ns par requête :

| Quoi | Trois médianes |
|---|---|
| recherche du jeu, sur la JVM | 725, 579, 689 |
| **même algorithme à plat, en Java** (témoin) | 357, 381, 438 |
| noyau Rust, par lot, sans traversée JNI | 282, 292, 295 |
| part Java d'un lot (écrire 6 `long`, relire 1 `int`) | 11, 8, 9 |

Quatre lancements précédents, sans le témoin, donnaient 502 à 603 pour le jeu et 256 à 312 pour
le noyau. La dispersion de la mesure du jeu est grande (475 à 725 selon la passe et la charge).

```
java -cp <classpath> tools/kernel-reference/ReferenceClimateTree.java overworld <fichier>
cargo run --release -p rfx-bench -- climate <fichier>
```

Le fichier `overworld` contient des données de Minecraft : il ne se commite pas.

## Lecture

1. **La plus grande part de l'écart avec le jeu ne vient pas du natif** : des tableaux
   contigus et la distance portée d'un niveau à l'autre donnent déjà l'essentiel en Java.
2. Le natif ajoute un écart plus petit (de l'ordre de 60 à 140 ns par requête ici), avant la
   traversée JNI (46 ns par lot, ADR-004).
3. **Le lot est le vrai obstacle.** Le jeu demande les biomes point par point ; une traversée
   par requête contredit R-700. Dans cette instance, la boucle qui demande les biomes d'une
   section appartient à un mod tiers (10,4 des 14,5 points de la famille biomes passent par
   elle) et un autre mod intercale sa propre sélection d'arbre : grouper demanderait de
   réécrire des sites tiers, ce que le moteur ne peut viser par leur nom (INV-12). Là où aucun
   mod ne remplace la boucle (second essai), le site à restructurer est celui du jeu, mais la
   sélection d'arbre intercalée reste sur le chemin.
4. Majorant grossier : la recherche pèse 9,3 % des échantillons de génération ; la diviser par
   deux rendrait **moins de 5 %** du processeur de génération. C'est un calcul à partir des
   mesures ci-dessus, pas un gain mesuré.

Aucun autre candidat de cet essai n'est à la fois pur, isolé et chaud : `NoiseChunk`,
aquifères et bruit forment un évaluateur entier (ADR-082).

## Où part le temps d'un remplissage, hors jeu (soir du 2026-12-04)

`tools/kernel-reference/TimeNoiseFill.java` rejoue la boucle de remplissage du jeu sur un
`NoiseChunk` de l'overworld vanilla (graine 42, cellules 4×8), sur le code réel du jeu, hors
Minecraft : ni écriture dans le chunk, ni structures, ni mélange d'anciens chunks. Un passage de
6 000 chunks après 300 de chauffe, un seul fil, Ryzen 7 5800X ; la charge du poste n'a pas été
relevée.

| Étape | Part | Médiane par chunk | p90 |
|---|---|---|---|
| total | 100 % | 16,01 ms | 21,78 ms |
| construction du `NoiseChunk` | 5,7 % | 0,82 ms | 1,46 ms |
| tranches de coins | 22,8 % | 3,64 ms | 4,95 ms |
| caches de cellule | 14,3 % | 2,33 ms | 3,64 ms |
| boucle bloc par bloc | 57,2 % | 9,15 ms | 12,47 ms |

Un premier passage de 200 chunks donnait 22,0, 14,0 et 58,1 %. Échantillons Flight Recorder
(réglage sans environnement ni liste des processus) du passage de 6 000 chunks, en tête de pile,
6 538 échantillons : aquifères 38,5 % (dont `Aquifer$NoiseBasedAquifer#m_207104_` seul 37,8 %),
bruit 24,4 %, interpolation 22,3 %, fonctions de densité 10,1 %. `java.util.ArrayList#forEach`
est en tête de 8,9 % des échantillons.

```
java -cp <classpath> tools/kernel-reference/TimeNoiseFill.java 6000
```

## Les classes du remplissage sont patchées par des mixins dans le modpack

Relevé des configurations de mixins des JAR du dossier `mods` de Skyzer Adventure V2, JAR
imbriqués compris, côtés commun et serveur ; la cible est lue dans l'annotation `@Mixin`.

| Classe du jeu | Mods qui la patchent |
|---|---|
| `NoiseChunk` | ModernFix (deux mixins) |
| `NoiseBasedChunkGenerator` | zfastnoise (deux), ModernFix, CustomNPCs, Lithostitched (accès) |
| `Beardifier` | YungsApi, Lithostitched |
| `RandomState` | Lithostitched (accès) |
| `DensityFunctions$HolderHolder`, `$Spline$Coordinate` | ModernFix |
| `Aquifer`, `OreVeinifier`, `levelgen.synth` | aucun mixin relevé |

**Conséquence** : dans ce modpack, la boucle de remplissage et son `NoiseChunk` ont un bytecode
final inconnu de RUSTFORGE-X (R-552) ; un noyau qui remplacerait le remplissage y serait refusé
par la règle de compatibilité. Les aquifères ne sont pas patchés, mais ils sont appelés bloc par
bloc depuis cette boucle : un lot demanderait de la réécrire (R-700). La liste des mixins ne dit
rien des transformateurs qui n'en sont pas.
