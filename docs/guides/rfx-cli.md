# `rfx-cli` : les commandes hors ligne

C-38, PARTIE 5.36, [ADR-094](../decisions/ADR-094.md). L'outil lit les fichiers qu'on lui
nomme et n'en modifie aucun.

Construction, depuis la racine du dépôt :

```powershell
cargo build --release -p rfx-cli
```

## Lister les unités d'une base

```powershell
target\release\rfx-cli.exe inspect <gameDir>\rustforgex\cache\workload.db --top 20
```

Options : `--owner <modid>`, `--heat cold|warm|hot|critical`, `--top <n>` (20 par défaut).
Le coût par tick est une **estimation** : appels par tick multipliés par la médiane par
appel, borne basse d'un compartiment d'histogramme. `0` veut dire jamais chronométrée, pas
gratuite.

## Expliquer une unité

```powershell
target\release\rfx-cli.exe explain <gameDir>\rustforgex\cache\workload.db 89cf5f9ea3ae517b
```

Options : `--mode safe|balanced|performance|experimental|debug`, `--cores <n>`.
La décision est recalculée avec le code du runtime, mais la base ne dit pas si le bytecode
final de la classe est connu : la fiche le suppose inconnu (`FORCE_SERIAL`, R-552) et
ignore `[overrides]`. Elle peut être plus restrictive que `/rfx why`.

## Comparer deux résultats de benchmarks

```powershell
target\release\rfx-cli.exe bench-report benchmarks\results\<reference>.json benchmarks\results\<candidat>.json
```

La sortie donne l'écart des médianes de chaque mesure commune, sans juger son sens. Un écart
n'est pas établi sur une seule répétition, ni quand les dispersions se chevauchent. Les
réserves (matériels différents, arbre modifié, niveaux différents) sont écrites en tête.

## Codes de sortie

`0` succès ; `1` fichier illisible, unité absente ou aucune mesure commune ; `2` ligne de
commande invalide.

## Pas encore là

`verify-jar` (voir ADR-094).
