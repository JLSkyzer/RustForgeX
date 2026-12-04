# RUSTFORGE-X

**Runtime adaptatif Java/Rust pour Minecraft Forge.**

RUSTFORGE-X observe un modpack Forge en fonctionnement, analyse ce qu'il fait
réellement, et ne déporte du travail vers du code natif que lorsque la correction de
cette transformation est prouvée. Quand la preuve manque, il reste en Java. Le jeu doit
se comporter exactement comme sans le mod.

- Cible : **Minecraft Java Edition 1.20.1 + Forge 47.x (Java 17)**
- Périmètre : client, serveur dédié, nombre arbitraire de mods Forge

## Ce que ce projet n'est pas

- ce n'est pas une réécriture de Minecraft en Rust ;
- ce n'est pas un traducteur automatique de bytecode arbitraire vers du natif : seul un
  sous-ensemble déclaré est supporté (CDC PARTIE 10.2), et cette limite est définitive ;
- ce n'est pas un mod qui promet un gain chiffré : le gain dépend entièrement du
  modpack, il est mesuré localement, jamais garanti.

## État de maturité

> **Développement en cours : jalon M4 (exécution sûre).** M0 est clos ; M1, M2 et M3 sont
> clos avec réserves.
>
> Le mod se charge dans Minecraft, observe les méthodes du jeu et des mods, les analyse,
> calcule des décisions et les explique (`/rfx why`). **Il ne change rien à la logique du
> jeu** : aucune décision n'est appliquée, et aucun gain n'est annoncé.

Progression détaillée : [`tasks/todo.md`](tasks/todo.md) · état pour un agent
reprenant le projet : [`docs/AGENT.md`](docs/AGENT.md).

## Installation

Aucune version n'a été publiée. Les JAR se construisent depuis les sources, puis
s'installent selon [`INSTALLATION.md`](INSTALLATION.md).

## Construire depuis les sources

```bash
./gradlew build
```

Prérequis et commandes complètes : [`BUILDING.md`](BUILDING.md).

## Documentation

| Fichier | Contenu |
|---|---|
| [`docs/spec/`](docs/spec/) | cahier des charges V1.0 — **source de vérité du projet** |
| [`docs/AGENT.md`](docs/AGENT.md) | carte du dépôt, jalons, invariants, procédures |
| [`docs/decisions/`](docs/decisions/) | ADR — une décision structurante par fichier |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | couches, composants, frontière FFI |
| [`CONFIGURATION.md`](CONFIGURATION.md) | toutes les options, plages et effets |
| [`SECURITY.md`](SECURITY.md) | modèle de menace, unsafe, SBOM |
| [`BUILDING.md`](BUILDING.md) | prérequis, commandes, dépannage de build |
| [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md) | symptômes courants, causes, actions |
| [`INSTALLATION.md`](INSTALLATION.md) | installer, vérifier, désinstaller |
| [`COMPATIBILITY.md`](COMPATIBILITY.md) | comportement face aux autres mods, verdicts, limites |
| [`BENCHMARKS.md`](BENCHMARKS.md) | métriques, méthode de mesure |
| [`RELEASING.md`](RELEASING.md) | processus de release et ce qui lui manque |

`RUST_MOD_SDK.md`, exigé par la PARTIE 27.1 du cahier des charges, sera rédigé avec le SDK
(jalon M8) : jamais avant, pour ne pas documenter des fonctionnalités inexistantes.

## Licence

Distribué sous licence [Apache 2.0](LICENSE). Toute redistribution, modifiée ou non,
doit conserver le fichier [`NOTICE`](NOTICE), qui crédite JLSkyzer / Erinium Group
(licence Apache, section 4 d). Décision consignée dans ADR-010.

RUSTFORGE-X ne redistribue ni Minecraft, ni Forge, ni aucun mod ou asset tiers.
