# Recherche d'un autre noyau candidat dans le modpack

- **Date** : 2026-12-04, fin d'après-midi
- **But** : le remplissage de terrain étant patché par des mixins dans le modpack
  (`generation-monde-jfr-2026-12-04.md`), chercher un code chaud, pur et non patché
  (décision de Killian : « autre candidat »).
- **Rien n'est activé.**

## Essai

```
python tools/essai-client/lancer_essai.py essai --chauffe 90 --profil 180 --sauts 30 --jfr \
    --prop rustforgex.general.enabled=false --max-min 30
java tools/essai-client/AnalyserCandidats.java essai.jfr classes.txt 17:44:40 [méthodes...]
python tools/essai-client/relever_mixins.py <instance>/mods mixins.json --client
```

Instance Skyzer Adventure V2, RUSTFORGE-X désactivé par configuration (confirmé au journal),
chantier, attente puis 30 sauts de génération. Échantillons comptés de la fin de la chauffe à la
fermeture. Un seul essai ; poste partagé avec d'autres sessions, charge non relevée.

Flight Recorder échantillonne les fils Java par roulement : les parts sont des estimations de
l'activité de chaque groupe, et ne comparent pas les groupes entre eux en temps processeur. Dans
ce modpack, les mondes tournent aussi sur les fils d'un mod (`dimthread`) et le fil de rendu
s'appelle `main` : les groupes sont reconnus par la pile, pas par le nom du fil.

## Ce qui est chaud

| Groupe (échantillons) | En tête | Nature |
|---|---|---|
| génération (15 560) | `ImprovedNoise` 11,5 %, `Long2IntOpenHashMap#find` 9,8 %, `Climate$RTree$SubTree` 8,3 %, `PalettedContainer#get` 7,6 %, aquifère 5,5 % | calcul pur par point, accès aux blocs |
| serveur (14 392) | tables de hachage (points d'intérêt, entités), `PalettedContainer`, verrous ; en inclus, les entités et leur IA, le bus d'événements | état du monde, impur |
| rendu (12 969) | bus d'événements et surcouches ; code de plusieurs mods | rendu, code de mods |
| autres (17 916) | `Arrays#fill` 64,8 % (un fil d'occlusion d'un mod de transport) ; occlusion d'Embeddium 6,1 % | code de mods |

## Mixins sur les candidats

3 331 mixins lus (configurations de tous les JAR, imbriqués compris, côtés commun, serveur et
client), 1 639 classes visées.

| Classe | Mixins | Pourquoi ce n'est pas un noyau |
|---|---|---|
| `synth.ImprovedNoise` | aucun | par point, appelé depuis le remplissage patché ; un lot d'une octave ne rapporte rien net (ADR-082) |
| `Aquifer$NoiseBasedAquifer` | aucun | par bloc, appelé depuis le remplissage patché ; un lot demanderait de réécrire celui-ci (R-700) |
| `Climate$RTree` et ses nœuds | ModernFix | bytecode final inconnu (R-552) ; le noyau `climate_tree` n'y serait pas applicable |
| `PalettedContainer` | FerriteCore, ModernFix, Saturn | accès à une structure Java, pas un calcul |
| `NoiseChunk` | ModernFix | déjà relevé |

**Conclusion** : cet essai ne désigne aucun code chaud à la fois pur, non patché, appelable par
lot et appartenant à une part notable du travail. La voie des noyaux écrits à la main ne trouve
pas de cible dans ce modpack, sur ce qui a été mesuré (monde de test, chantier, génération).

## Deux observations hors du périmètre de RUSTFORGE-X

1. **Recherche dans le cache de hauteur de l'aquifère** : `Long2IntOpenHashMap#find`, appelée à
   1 525 échantillons sur 1 526 par `NoiseChunk#preliminarySurfaceLevel` depuis l'aquifère,
   pèse 9,8 % des échantillons de génération du modpack contre 0,2 % hors jeu sur le code du jeu
   (10 sur 6 538). Les échantillons tombent dans la boucle de sondage (octet 103 de la
   méthode) : les chaînes de sondage sont longues. **Cause inconnue** ; hypothèses non
   vérifiées : table bien plus grande qu'en vanilla, ou accès concurrent à un même
   `NoiseChunk`.
2. **Un fil d'un mod de transport** (`Arrays#fill` sous la remise à zéro de son cache
   d'occlusion) est trouvé en Java à peu près aussi souvent que le fil de rendu. RUSTFORGE-X ne
   patche aucun mod par son nom (INV-12) et un remplissage de tableau n'a rien à gagner en
   natif.
