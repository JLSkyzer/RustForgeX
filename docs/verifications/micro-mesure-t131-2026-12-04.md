# T-131 — coût par niveau de sonde (micro-mesure JMH)

Observation locale du 2026-12-04, **un seul passage** de la campagne.

```bash
./gradlew jmh -Pjmh.args="ProbeCost -foe true"
```

## Conditions

- JMH 1.37, 3 JVM, 5 itérations de chauffe puis 5 de mesure d'une seconde : 15 mesures par
  ligne. JDK 17.0.20.1 (HotSpot, G1 par défaut). AMD Ryzen 7 5800X, Windows 11.
- Poste partagé : charge processeur relevée à 55 % et deux processus Java présents au
  départ, verrou Minecraft tenu pendant la mesure. Les écarts ci-dessous portent cette
  réserve.
- Une invocation fait 1 000 appels sondés sur 64 sondes puis vide le tampon. Le pont est
  simulé : le traitement natif des enregistrements n'est pas compté. Aucun enregistrement
  écarté (vérifié à chaque essai).

## Résultats (ns par appel, intervalle de confiance à 99,9 % de JMH)

| Mesure | Score | Écart à « sans sonde » | Seuil du cahier (PARTIE 5.4) |
|---|---|---|---|
| sans sonde | 0,162 ± 0,068 | — | — |
| sonde éteinte | 0,729 ± 0,041 | ≈ 0,6 | aucun |
| `COUNTER` | 4,697 ± 0,325 | ≈ 4,5 | < 5 ns : tenu de peu |
| `TIMED` | 57,015 ± 0,775 | ≈ 56,9 | < 40 ns : **non tenu** |
| `DEEP` | 59,169 ± 4,439 | ≈ 59,0 | < 150 ns : tenu |
| deux lectures de `System.nanoTime()` seules | 53,251 ± 1,181 | ≈ 53,1 | — |

## Lecture

- **T-131 échoue pour `TIMED` sur ce poste.** L'essentiel du coût est la double lecture de
  l'horloge, que la définition même du niveau impose (« `System.nanoTime()` entrée/sortie ») :
  le reste de la sonde pèse quelques nanosecondes. Aucune réécriture de la sonde ne
  ramènerait `TIMED` sous 40 ns ici tant qu'il lit deux fois cette horloge.
- `DEEP` ne fait aujourd'hui rien de plus que `TIMED` : ni pile de contexte ni compteur
  d'allocation n'y sont écrits. Son seuil tenu ne dit rien de la fiche complète.
- La marge de `COUNTER` est du même ordre que la réserve de mesure d'un poste chargé.
- Le seuil du cahier n'est pas modifié ; l'écart est consigné par ADR-093 (décision de
  Killian).
- T-154 n'est pas mesuré : le proxy qu'il vise n'existe pas (ADR-092).
