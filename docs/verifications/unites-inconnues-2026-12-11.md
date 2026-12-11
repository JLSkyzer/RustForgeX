# Pourquoi les unités analysées en jeu sont toutes « inconnues »

- **Date** : 2026-12-11
- **Données** : base `workload.db` de la session longue `2026-12-11_06-49-29-essai` (copie du
  modpack), lue avec `rfx-cli inspect` et `explain` ; banc `dataflow` du 226412f
  (`benchmarks/results/dataflow-1796958562-226412f.json`).
- **Rien n'a été modifié ni activé.**

## Constat

- 45 unités décrites, 45 inconnues. Ce sont les plus coûteuses : rendu (minimap, Jade), boucles
  du serveur, quelques méthodes de mods et de Minecraft.
- Toutes ont des appels non résolus, y compris les plus petites (graphe d'une seule méthode, de
  3 à 20 appels non résolus).
- Exemple vérifié au bytecode : `Viewport#isBoxVisible` n'appelle que `AABB.equals` sur son
  paramètre et `Frustum.testAab`, une interface. L'ensemble des implémentations possibles n'est
  pas fermé : l'analyse ne conclut pas.
- Hors jeu, sans aucun mod, 200 racines `tick()V` de Minecraft donnent déjà 186 unités
  inconnues. Sur 18 300 appels non résolus, 12 843 visent une interface ouverte et 3 002 sont
  mégamorphes.
- 38 des 45 unités sont affichées « reflexion ». Depuis 927ab8e, une unité déjà inconnue dont
  les initialiseurs ne sont pas explorés est tenue pour réflexive (ADR-114) : ce mot ne prouve
  pas qu'un appel réflexif a été vu. La décision reste `JAVA_ONLY` dans les deux cas.

## Conclusion

Ce n'est pas un défaut : c'est `UNKNOWN = CONSERVATIVE` appliqué à un jeu ouvert. En l'état,
**l'analyse automatique ne désignera aucun candidat** sur ce modpack. La voie des noyaux écrits
à la main n'en avait pas trouvé non plus
(`recherche-candidat-jfr-2026-12-04.md`). M4 n'a donc aujourd'hui aucune cible pour sa sortie
« premier `RUST_OFFLOAD`, gain mesuré ».

## Voies, à décider par Killian

1. Garder RustForgeX comme outil d'observation et d'analyse, M4 en attente.
2. Spéculer sous garde : vérifier à l'exécution que les receveurs sont les classes analysées,
   sinon revenir au Java d'origine. C'est un changement d'architecture, avec son ADR ; aucun
   gain n'est établi.
3. Chercher un autre candidat à la main, par exemple la recherche dans le cache de hauteur de
   l'aquifère (observation n° 1 du 2026-12-04, cause inconnue).
