# RELEASING

Processus de release. Référence normative : cahier des charges, PARTIE 25 (composant
C-40).

**Aucune release n'a été publiée, et en publier une est une décision de Killian** (contrat
agent, section 5). Ce document dit ce que le processus exige et ce que le dépôt sait déjà
faire.

## Versionnement (PARTIE 25.1)

SemVer `MAJOR.MINOR.PATCH`, suffixe `-rc.N` pour les candidates. `MAJOR` : changement
d'ABI, de schéma de cache non migrable, ou de comportement. Le nom du fichier porte la
cible : `rustforgex-1.0.0-mc1.20.1-forge47.jar`. La version est `mod_version` dans
`gradle.properties`.

## Pas à pas

1. Partir d'un clone propre, sur le tag de la version.
2. Mettre à jour `CHANGELOG.md` : section de la version, date, contenu.
3. `./gradlew clean`
4. `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`
5. `./gradlew build artifactVerify` sur **chaque** plateforme annoncée : un build ne
   contient que le natif de sa machine.
6. `./gradlew runGameTestServer`, puis relire `run/logs/debug.log`.
7. Test d'installation propre ([`INSTALLATION.md`](INSTALLATION.md)) sur Windows et Linux,
   client et serveur dédié.
8. Joindre les résultats de benchmark ([`BENCHMARKS.md`](BENCHMARKS.md)) ; aucun chiffre
   n'est annoncé sans son fichier de résultats (R-910).
9. Signature (facultative), puis publication.

R-890 : une release ne doit pas être publiée si un seul test échoue ou si la vérification
d'artefact signale une anomalie.

## Contenu d'une release (PARTIE 25.2)

Le JAR du mod **et** le JAR de lancement (ADR-019), `SHA256SUMS`, l'extrait de
`CHANGELOG.md`, `LICENSE`, `NOTICE`, `README.md`. Le mod synthétique de charge
(`rustforgex-bench-synth`) n'est jamais joint.

Ne sont jamais redistribués : Minecraft, Forge, un mod ou un asset tiers.

## Vérification d'artefact (PARTIE 25.4)

| Contrôle | Aujourd'hui |
|---|---|
| contenu des deux JAR limité à ce qui est prévu, aucun fichier tiers | `artifactVerify` |
| aucune classe de test embarquée | `artifactVerify` |
| empreintes des natifs valides | `artifactVerify` |
| natifs présents pour les plateformes annoncées | à vérifier à la main |
| `mods.toml` : identifiant, version, dépendances | à vérifier à la main |
| licences des dépendances embarquées dans `NOTICE` | à vérifier à la main |
| taille du JAR dans la plage attendue (± 20 %) | non outillé |
| version du manifeste égale au tag | non outillé |
| chargement sur Forge 47.x, client et serveur | à la main |

## Ce qui manque avant une première release

- un build multi-plateforme réunissant les natifs dans un seul JAR (`buildAll` de la
  PARTIE 25.3 n'existe pas) ;
- le nom de fichier de la PARTIE 25.1 ;
- les contrôles « non outillés » ci-dessus ;
- une campagne `heavy` dont les résultats puissent être joints ;
- le test d'installation propre sur Linux.
