# Essai de RUSTFORGE-X dans la copie d'un vrai modpack, sans intervention

Outils de **développement**, hors du mod livré : rien de ce dossier n'est dans les JAR de
RUSTFORGE-X. Ils servent à mesurer RUSTFORGE-X dans un modpack réel (jalon M4, ADR-073)
pendant que personne n'est devant l'écran.

**État** : outils de mesure locaux, écrits pour un poste Windows avec le lanceur CurseForge.
Aucun chemin ni identifiant personnel n'est dans le code : tout part du dossier de
l'utilisateur de la session, le joueur est lu dans le `usercache.json` de l'instance, et
l'instance se change par la variable d'environnement `RFX_INSTANCE`. Le dossier de
l'instance, la version de Forge et le nom du monde de test sont en tête de `lancer_essai.py`.

**Jamais sur une instance CurseForge** : ce sont les modpacks de l'utilisateur, avec lesquels
il joue. L'essai tourne sur une **copie** placée hors de CurseForge (par défaut
`RFX-Instance-Essai`, à côté du dépôt) ; le script refuse tout dossier sous
`curseforge/minecraft/Instances`. La copie a son monde source `saves/Test`.

## Pourquoi un pilote

Un agent n'a ni clavier ni souris. La méthode est celle de la BDC (« Un agent pilote seul un
client Minecraft par un mod de développement qui joue un scénario sur `RenderTickEvent` ») :
un petit mod, le **pilote**, joue le scénario dans le jeu lui-même, avec de vraies commandes
tapées par le joueur, et ferme le jeu proprement. Aucune simulation de clics au niveau de
Windows, et la fenêtre n'a pas besoin du focus.

## Les fichiers

| Fichier | Rôle |
|---|---|
| `pilote/` | Le mod pilote (Forge 1.20.1, projet Gradle à part). **Inerte** sans la propriété système `rfxessai.scenario` : le laisser dans `mods/` ne change rien. |
| `lancer_essai.py` | Prend le verrou de lancement, sauvegarde, prépare, lance le client, surveille, collecte, restaure, libère le verrou. |
| `analyser_essai.py` | Résume un dossier de résultats : journal du pilote, lignes de RUSTFORGE-X, chat, métriques, crashs, relevé des gestionnaires d'événements. |
| `generer_chantier.py` | Écrit `chantier.txt`, les commandes qui bâtissent le banc d'essai. |
| `MfEncoder.cs` | Encodeur MP4 (WinRT, sans ffmpeg), repris de la source d'AXIONENGINE ; à compiler avec le `csc` de Windows (voir la BDC). Sorties dans `build/`, ignoré par Git. |
| `scan_mixins_jei.py` | Liste les mixins d'un dossier `mods/` qui visent un mod donné (par défaut JEI). Ne modifie rien. |
| `relever_mixins.py` | Associe chaque classe visée à ses mixins, JAR imbriqués compris (lecture de l'annotation `@Mixin`). Ne modifie rien. |
| `AnalyserJfr.java` | Répartit les échantillons de génération d'un enregistrement `--jfr` par famille de code. |
| `AnalyserCandidats.java` | Méthodes chaudes par groupe de piles (serveur, rendu, génération, autres) et appelants de méthodes choisies. |
| `patch_mixin.py` | Retire **un mixin** de la configuration d'un JAR, en gardant l'original ; `--restaurer` annule. |

## Construire le pilote

```bash
./gradlew -p tools/essai-client/pilote build
```

Produit `pilote/build/libs/rfxessai-1.0.jar`, réobfusqué (noms de production).

## Lancer un essai

```bash
python tools/essai-client/lancer_essai.py essai --froid       # premier essai, base d'unités vide
python tools/essai-client/lancer_essai.py reprise             # relance sur le même monde : démarrage à chaud
python tools/essai-client/lancer_essai.py --dry-run essai     # montre la commande, ne lance rien
python tools/essai-client/lancer_essai.py --restaurer         # annule les changements d'un essai interrompu
```

Scénarios :

- `essai` : entrée en jeu, commandes autorisées, `/rfx status`, **chantier** (voir plus bas),
  chauffe, `/rfx top 20`, `/rfx why` sur les trois premières unités, `/rfx profile`, à nouveau
  `top` et `why`, `/rfx report`, `/rfx status`, fermeture. Avec `--sauts N`, le joueur saute
  ensuite de chunk en chunk (génération réelle du monde du modpack). Avec `--sans-chantier`,
  il joue dans la grotte du monde de test, avec 240 mobs.
- `film` : le même chantier, filmé à 10 images par seconde (1280 x 720, bandeau de légende
  avec les mesures du serveur et le vrai `/rfx top`), encodé en MP4 à 2,5 Mbit/s pour tenir
  sous la limite d'envoi d'un fichier (30 Mio) ; les images sont supprimées après l'encodage.
  Pour juger une vidéo : `MfEncoder.exe --verifier <film.mp4> <dossier> <secondes...>` extrait
  des images, avec des **chemins à antislash** (l'API Windows refuse les autres).
- `reprise` : même monde, base d'unités conservée, `/rfx status`, attente, `/rfx top`,
  `/rfx report`, fermeture. C'est le **démarrage à chaud** (T-384).
- `demarrage` : entrée en jeu et attente seulement ; pour vérifier que le jeu démarre.
- `deux-mondes` : un monde mesuré, quitté par le menu, puis rouvert dans la même session et
  mesuré à nouveau (`--chauffe` vaut pour chacun) ; le runtime doit survivre au premier.

`--jfr` enregistre en plus la JVM du jeu avec Flight Recorder (`essai.jfr` dans le dossier de
résultats, écrit seulement si le jeu se ferme normalement). Le réglage est `profile` du JDK du
jeu, sans les événements qui décrivent la machine (variables d'environnement, propriétés et
arguments de la JVM, liste des processus ; `sobre.jfc` à côté du résultat). Les enregistrements
faits avant le 2026-12-04 les contiennent ; aucun ne sort de l'instance ni ne se commite.

Les durées se règlent par `--chauffe`, `--profil` et `--max-min`. Une limite de temps dure
ferme le jeu, et ne tue **que** le processus lancé par le script.

## Ce que l'essai touche dans l'instance, et comment c'est annulé

Tout est consigné dans `<instance>/rfx-essai/sauvegarde/<horodatage>/actions.json` et défait
à la fin de l'essai, **même en cas d'erreur** (bloc `finally`) ; `--restaurer` défait ceux
d'un essai tué de force.

Gardes, depuis le 2026-12-05 :

- une action qui ne se défait pas **reste au journal** (avec les plus anciennes sur le même
  fichier), l'essai rend un code d'échec et `resume.json` porte `restauree: false` ;
- aucun essai ne démarre tant qu'une sauvegarde est en attente, ni quand un jeu est déjà ouvert
  sur l'instance (lecture des lignes de commande Java ; sans réponse, refus) ;
- `--restaurer` refuse de passer sous un verrou pris ou un jeu ouvert, défait de la plus récente
  à la plus ancienne et s'arrête au premier échec. Après un script tué de force, le verrou reste
  écrit : vérifier qu'aucun jeu ne tourne, le vider à la main, puis `--restaurer` ;
- si le jeu lancé ne peut pas être arrêté, rien n'est restauré sous lui et le verrou reste pris.

Tests, sans instance ni jeu : `python -m unittest discover -s tools/essai-client -p "test_*.py"`.

| Changement | Défait par |
|---|---|
| `options.txt` copié avant, remis après (le jeu le réécrit à la fermeture) | `restaurer` |
| JAR de RUSTFORGE-X du dépôt installés avec `--jar-courant` (remplacés, ou retirés s'ils n'y étaient pas) | `restaurer` |
| `CrashAssistant*.jar` déplacé dans `rfx-essai/retires/<horodatage>/` (RUSTFORGE-X refuse d'analyser avec lui, ADR-059) | `restaurer` |
| `rustforgex/cache/workload.db` déplacé avec `--froid` (démarrage à froid) | `restaurer` |
| le pilote copié dans `mods/`, retiré ensuite | `restaurer` |
| le monde `saves/rfx-essai`, copie de `saves/Test` | à supprimer à la main ; l'original n'est **jamais** ouvert |

Les JAR patchés par `patch_mixin.py` ne sont **pas** défaits à la fin d'un essai : un
correctif de compatibilité est fait pour rester. Leurs originaux sont dans
`rfx-essai/originaux/`, et `patch_mixin.py <instance> --restaurer` les remet, sauf un mod mis à
jour ou renommé depuis le patch : il est laissé tel quel et son ancien original est désigné.

## Le chantier

`generer_chantier.py` écrit `chantier.txt` (343 commandes), que le pilote envoie au joueur à un
débit mesuré. Une grande plateforme à 200 de hauteur, loin de toute grotte :

- 10 rangées Create : un moteur créatif et 75 arbres de transmission chacune ;
- 10 anneaux de 42 trémies où des objets circulent sans fin ;
- 74 fours et hauts fourneaux, minerai et charbon pour des heures ;
- 26 paires d'observateurs qui s'appellent l'un l'autre ;
- un enclos clôturé de 120 villageois, 120 vaches, 60 moutons et 40 poules ;
- jour fixe, ni météo ni apparition de mobs hostiles, qui fausseraient la mesure.

Les états de blocs Create viennent des fichiers `blockstates` du JAR du modpack. Une commande
refusée apparaît dans le journal du pilote (« ERREUR DE COMMANDE ») et dans `termine.json`.

## Le verrou de lancement

Plusieurs sessions d'agents lancent Minecraft sur cette machine, et deux lancements à la fois
la figent. `lancer_essai.py` suit la procédure de `~/.claude/CLAUDE.md` (section 11) : il lit
`~/.claude/lancement-minecraft.txt`, s'inscrit dans la file d'attente s'il est pris, n'attend
pas au premier plan de l'agent, et le vide à la fin, réussite ou échec. Sa ligne porte un jeton
propre au processus : une autre session de ce projet n'est pas confondue avec lui. Une inscription
faite à la main dans la file (ligne commençant par `RUSTFORGE-X`, sans jeton) est reprise.

## Écarts à une partie normale

À connaître avant d'interpréter une mesure :

- JVM : `-Xmx8G` sans `AlwaysPreTouch`, alors que le lanceur de l'utilisateur donne 12 Go.
- Joueur hors ligne (`--accessToken 0`) : sans effet en solo, mais pas de session Mojang.
- Fenêtre de 1280 x 720.
- Le joueur est en spectateur pendant les sauts.
- Crash Assistant est retiré pendant l'essai.
- La souris n'est jamais capturée : le pilote met le jeu en état « inactif » à chaque image,
  chaque tick et chaque fermeture d'écran, et annule les clics dans le monde (BDC : « Sur
  Minecraft 1.20.1 un client qui se croit inactif ne capture jamais la souris »). Le poste
  reste utilisable pendant l'essai. Vrai à partir du pilote du 2026-12-03 ; les essais
  antérieurs capturaient la souris.
- Un monde de test de 26 Mo, pas la base d'un joueur : les unités chaudes sont celles du
  jeu de base et des mods qui tournent partout, pas celles d'une usine Create.

## Pourquoi `patch_mixin.py`

Quand un mod met à jour une bibliothèque (ici JEI), les mixins d'un autre mod qui visent
cette bibliothèque peuvent ne plus correspondre à sa signature, et le chargement échoue
(`InvalidInjectionException`). Retirer **ce seul mixin** de la liste de la configuration
laisse le reste du mod intact ; seule la fonction qu'il assurait est perdue. Aucune classe n'est
modifiée, seul le JSON. Un JAR signé est refusé.
