# C-06 étape 2 — le relevé des gestionnaires sur un vrai modpack

Observation locale du 2026-12-04, **un seul essai**, lancé à la demande de Killian.

```bash
python tools/essai-client/lancer_essai.py essai --jar-courant --chauffe 90 --profil 180 --sauts 30 --max-min 30
python tools/essai-client/analyser_essai.py <dossier de résultats>
```

## Conditions

- Instance Skyzer Adventure V2 (Forge 47.4.20), copie du monde de test, chantier habituel,
  puis 30 sauts. JAR du dépôt au commit `3cb7c7a`, posé le temps de l'essai ; instance
  restaurée ensuite.
- Poste partagé avec d'autres sessions de développement ; seul Minecraft de la machine
  d'après le verrou.
- En monde après 192,9 s ; scénario déroulé en entier ; jeu fermé normalement (code 0),
  aucun rapport de crash.

## Le relevé (`rfx-events-*.json`, écrit par `/rfx report`)

| Mesure | 1er rapport | 2e rapport |
|---|---|---|
| Échec de lecture | aucun | aucun |
| Types d'événements | 63 | 66 |
| Gestionnaires | 929 | 944 |
| Sans mod, sans cible ou sans priorité | 0 | 0 |

Sur le second : 131 propriétaires distincts, tous des identifiants de mods ; aucune chaîne
dont les priorités sortent de l'ordre `HIGHEST` → `LOWEST`.

Types les plus écoutés : `EntityJoinLevelEvent` (120 gestionnaires, 41 propriétaires),
`PlayerLoggedInEvent` (87, 63), `LivingTickEvent` (83, 36), `PlayerTickEvent` (82, 38),
`AttachCapabilitiesEvent` (73, 45), `ServerTickEvent` (67, 50).

RUSTFORGE-X apparaît dans le relevé (134 gestionnaires) : l'auditeur de l'étape 1 est posé
sur chaque type observé. Un lecteur du fichier doit l'écarter pour parler du modpack seul.

## Régressions

- Aucune ligne `ERROR` ou `FATAL` au nom de RUSTFORGE-X, aucune trace de pile
  `dev.rustforgex` ; 492 lignes d'erreur du modpack, autant qu'à l'essai du même jour à
  03:44.
- `rfx.hook.errors` à 0 partout, `rfx.hook.disabled` 0, `rfx.instr.transform_failures` 0,
  7 919 méthodes sondées (7 899 à 03:44).
- Valeurs du dernier rapport, avec l'étendue des neuf essais armés à 600 s de profilage
  faits du 3 décembre 21:51 au 4 décembre 03:44 : `rfx.tick.hook_budget_exceeded` 12
  (4 à 14), `rfx.tick.worst_hook_ns`
  0,98 ms (0,67 à 9,11 ms), `rfx.profiler.mspt_pct` 0,17, `rfx.profiler.overhead_pct` 0,05.

**Limite de la comparaison** : aucun essai armé antérieur n'avait ces paramètres (30 sauts,
180 s de profilage). `rfx.events.dispatched` atteint 106 millions pour 10 945 ticks, contre
20 millions pour environ 17 000 ticks dans les essais à 6 sauts ; un essai à 0 saut en
comptait déjà 32 millions pour 4 025 ticks. L'écart dépend donc fortement du scénario, et
ce rapport ne dit pas quels types le portent. Aucune conclusion de performance n'en est
tirée.

## Observé en passant

`rustforgex-launch` signale huit archives Forge « illisibles » dans le dossier
`libraries` de CurseForge, à chaque essai armé. Celle qui a été ouverte
(`forge-1.20.1-47.4.20.jar`) pèse 10 octets : le message est exact et le jeu n'en souffre
pas. Les sept autres n'ont pas été vérifiées.
