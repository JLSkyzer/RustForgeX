# INSTALLATION

Procédure pour installer RUSTFORGE-X dans un jeu. Référence : cahier des charges,
PARTIE 27.1.

**Aucune version n'a été publiée.** Les JAR se construisent depuis les sources
([`BUILDING.md`](BUILDING.md)). La version actuelle observe, mesure et analyse : **elle ne
change rien à la logique du jeu** et ne promet aucun gain.

## Prérequis

| Élément | Valeur |
|---|---|
| Minecraft | Java Edition 1.20.1 |
| Forge | 47.x |
| Java | 17 |
| Plateforme | celle sur laquelle le JAR a été construit : Windows x86_64, Linux x86_64 ou Linux aarch64 (au mieux) |

Un build ne contient que la bibliothèque native de la machine qui l'a produit. Sur une
autre plateforme, le mod se charge, se déclare inactif et le jeu tourne normalement.

## Installer

1. Faire une copie de l'instance, ou au moins du monde : c'est une version de
   développement.
2. Copier **les deux** fichiers de `build/libs/` dans le dossier `mods/` :
   - `rustforgex-<version>.jar`, le mod ;
   - `rustforgex-launch-<version>.jar`, le transformateur de lancement (ADR-019).
3. Lancer le jeu.

Leurs empreintes SHA-256 sont écrites dans `build/libs/SHA256SUMS` par la tâche
`./gradlew artifactVerify`.

Sans le second JAR, le mod démarre et répond à `/rfx status`, mais **ne pose aucune
sonde** : il n'observe aucune méthode. `/rfx status` le dit.

## Vérifier

Les commandes `/rfx` demandent le niveau de permission 3 : être opérateur sur un serveur,
ou avoir les triches activées en solo (menu Échap → « Ouvrir au LAN » → autoriser les
triches).

```text
/rfx status
```

indique si le runtime natif est actif, si l'instrumentation est armée, et ce qui est
dégradé le cas échéant. La suite des commandes est décrite dans
[`docs/guides/essai-modpack.md`](docs/guides/essai-modpack.md), et les symptômes courants
dans [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md).

## Ce que le mod écrit sur le disque

Dans `<répertoire de jeu>/rustforgex/` :

| Dossier | Contenu |
|---|---|
| `config/rustforgex.toml` | les options ([`CONFIGURATION.md`](CONFIGURATION.md)) |
| `cache/` | la base des unités de travail, relue au lancement suivant |
| `reports/` | les rapports de `/rfx report` |
| `crash/` | les incidents de RUSTFORGE-X lui-même, s'il y en a |

Si ce répertoire n'est pas utilisable pour la bibliothèque native, elle est extraite dans
le répertoire temporaire du système.

Rien ne quitte la machine : le mod n'ouvre aucune connexion réseau.

## Désactiver sans désinstaller

Dans `rustforgex.toml`, section `general` : `enabled = false` (le natif n'est même pas
extrait), ou au lancement : `-Drustforgex.general.enabled=false`.

## Désinstaller

1. Supprimer les deux JAR de `mods/`.
2. Supprimer, si on le souhaite, le dossier `<répertoire de jeu>/rustforgex/`.

Le mod n'ajoute ni bloc, ni objet, ni donnée propre au monde : un monde joué avec lui
s'ouvre sans lui.
