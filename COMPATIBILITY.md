# COMPATIBILITY

Comportement de RUSTFORGE-X face aux autres mods. Référence : cahier des charges,
PARTIE 27.1 et 5.31.

## Principe

**Ce qui n'est pas connu est traité comme dangereux** (UNKNOWN = CONSERVATIVE). Le moteur
ne contient aucun nom de mod (INV-12) : une restriction visant un mod ne peut venir que de
vous, dans le fichier de configuration.

La version actuelle **n'applique aucune décision au jeu**. Les verdicts ci-dessous sont
calculés et expliqués par `/rfx why` ; ils ne modifient aucun comportement.

## Ce que le mod fait aux autres mods

- Il pose des **sondes de mesure** dans les méthodes des classes chargées, y compris celles
  de Minecraft et de Forge, par un `ITransformer` de ModLauncher (ADR-019). Il n'utilise
  aucun mixin.
- Ne sont jamais sondés : les classes de la plateforme Java et de RUSTFORGE-X, les
  constructeurs, les initialiseurs de classe, les méthodes abstraites ou natives, les
  méthodes trop courtes, et les méthodes `synchronized` courtes.
- Ne sont pas non plus désignées comme cibles : les classes mixin elles-mêmes, et le code
  de rendu (`net/minecraft/client/`, `com/mojang/blaze3d/`) ; sur un serveur dédié, toute
  classe qui référence du code client.
- Une accroche de RUSTFORGE-X qui échoue cinq fois est désactivée, avec un incident écrit
  dans `rustforgex/crash/`.

## Limites de l'analyse

L'analyse statique (graphe d'appels et ce qui en découle) lit le bytecode des archives. Elle
ne peut affirmer quelque chose que si ce bytecode est bien ce qui s'exécute.

| Situation | Effet |
|---|---|
| classe visée par un mixin, un access transformer ou un coremod | tenue pour inconnue |
| un mod peut définir des classes à l'exécution | analyse en **monde ouvert** : un appel virtuel qui n'est fixé ni par `final` ni par `private` reste non résolu (ADR-077) |
| un service de transformation ou un greffon de lancement de ModLauncher inconnu est présent | **aucune analyse** ; la mesure continue |
| coremod dont les cibles ne peuvent pas être lues | **aucune analyse** ; la mesure continue |

Les services connus sont ceux de Forge, de Mixin et de RUSTFORGE-X. Le journal nomme le
fournisseur qui a fait abandonner l'analyse. Dans l'instance d'essai, un assistant de rapport
de plantage apporte un tel service : le banc d'essai le met de côté le temps de la mesure.

## Verdicts de compatibilité (C-33, ADR-067)

Du moins au plus restrictif ; le niveau est le niveau de transformation maximal autorisé.

| Verdict | Niveau maximal | Sens |
|---|---|---|
| `ALLOW` | TL6 | aucune restriction |
| `FORCE_PARALLEL` | TL3 | parallélisme permis, pas de déport |
| `FORCE_SERIAL` / `FORCE_BATCH` | TL2 | pas de parallélisme / pas de déport |
| `FORCE_JAVA` | TL0 | le code reste en Java tel quel |
| `DISABLE` | aucun | jamais transformé |

Sources, de la plus prioritaire à la moins prioritaire ; la première qui s'exprime décide,
et en son sein le verdict le plus restrictif l'emporte :

1. vos règles (`[overrides]`) ;
2. une quarantaine ;
3. les propriétés détectées : transformateur concurrent sur la classe ⇒ `FORCE_SERIAL` ;
   réflexion dans le graphe d'appels ⇒ `FORCE_SERIAL` ; version de classe non supportée ⇒
   `FORCE_JAVA` ;
4. des règles apprises (aucune à ce jour) ;
5. le défaut, `ALLOW`.

## Restreindre un mod ou une méthode

Dans `rustforgex.toml` :

```toml
[overrides]
force_java   = ["examplemod", "othermod:net.example.Machine#tick"]
force_serial = []
disable      = []
```

Un redémarrage est nécessaire. `disable` retire aussi l'observation : aucune sonde sur ce qu'il vise (ADR-096). Détails :
[`CONFIGURATION.md`](CONFIGURATION.md).

## Quarantaine

Un retour arrière qui met en cause un **résultat** (divergence, exception ou panic du code
optimisé, corruption) met l'unité en `FORCE_JAVA` : un verdict, un motif, une date et
l'empreinte au moment de l'incident. Elle est levée dès que l'empreinte change. Sa
conservation dans `rustforgex/cache/compatibility.db` est écrite côté natif (ADR-095), mais
**rien ne l'appelle encore** : sans code transformé, aucun incident ne peut naître, et le jeu
ne crée ni ne lit ce fichier.

## Ce qui n'est pas vérifié

Aucune liste de mods compatibles n'est publiée. Les essais en jeu portent sur une instance
Forge 1.20.1 de 347 mods ([comptes rendus](docs/verifications/)) ; ils ne disent rien d'un
autre ensemble de mods.
