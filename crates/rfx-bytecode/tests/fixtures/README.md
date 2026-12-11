# Classes de test de C-07, C-11, C-12 et C-13 (ADR-050, ADR-055, ADR-057, ADR-058)

`src/fixtures/*.java` sont écrites pour ce projet ; `classes/` en est la compilation,
versionnée pour que les tests Rust n'aient pas besoin d'un JDK. Aucune classe tierce
(Minecraft, Forge, mod, JDK) n'est redistribuée ici.

Après toute modification d'une source, recompiler depuis ce répertoire, puis relancer
`cargo test -p rfx-bytecode -p rfx-analyzer` :

```bash
javac --release 17 -encoding UTF-8 -d classes src/fixtures/*.java
javac --release 17 -encoding UTF-8 -d classes src/corpus/*.java $(find src/net -name "*.java")
javac --release 17 -encoding UTF-8 -d classes src/audit/*.java
javac -source 17 -target 17 -encoding UTF-8 --patch-module java.base=src/stubs \
    -d classes/stubs src/stubs/java/lang/Throwable.java
```

Compilé avec `javac 17.0.20.1` (Eclipse Adoptium). Le bytecode couvre ce que les tests
attendent — à vérifier avec `javap -c -p -cp classes fixtures.Calls` après une
recompilation :

- `invokestatic`, `invokespecial` (privé, constructeur, `super`), `invokevirtual`,
  `invokeinterface`, méthode par défaut ;
- `invokedynamic` de deux lambdas (`LambdaMetafactory`) et d'une concaténation
  (`StringConcatFactory`) ;
- `tableswitch`, `lookupswitch`, `iinc_w` (préfixe `wide`) ;
- réflexion (`Method.invoke`, `MethodHandle.invokeExact`), récursion directe et
  mutuelle, une chaîne de vingt appels et un éventail de 8 × 8 ;
- références de méthode virtuelles (`REF_invokeVirtual` : `Dog::sound`,
  `String::length`), et une implémentation unique qui hérite sa méthode d'une classe
  du JDK (`ThreadJob extends Thread`) ;
- une méthode par défaut connue, dans une classe qui implémente aussi une interface
  du JDK (`Item implements Named, Comparable`) ;
- les mêmes cas par une **classe** plutôt qu'une interface (ADR-051) : trois et cinq
  sous-classes (`Vehicle`, `Tool`), méthode par défaut héritée (`Speaker`), interface
  du JDK voisine (`Labelled`), méthode héritée de `Thread` (`Worker`) ;
- une méthode exécutée dans une classe intermédiaire (`Top`, `Middle`, `Leaf`).

`Flow` sert au décodeur d'instructions de C-11 (ADR-055) : `dup_x1`, `dup_x2`, `dup2`,
`dup2_x1`, `dup2_x2`, `pop2` sur des valeurs longues, `try`/`catch`/`finally`,
`synchronized`, `multianewarray`, `ldc` de chaque nature, conversions, et plus de 256
emplacements locaux (`iload_w`, `dstore_w`, `iinc_w`). Vérifier avec
`javap -c -p -cp classes fixtures.Flow`.

`Effects` sert à l'analyse de flux de données de C-11 : écritures sur le receveur, un
paramètre ou la jonction de deux, alias d'un tableau lu dans un champ, statiques,
verrou, `athrow` hors gestionnaire ou sous un gestionnaire d'un autre type, exception
attrapée puis écrite, variable locale modifiée dans un bloc protégé, plusieurs
`return`, boucle ; tableaux restés locaux ou échappés par transitivité.

`Interproc` sert à la phase interprocédurale : constructeur et fabrique locaux,
publication, écriture par paramètre, échappement par un appelé, `return this`,
récursion, paramètre rangé dans un objet rendu, lambda, concaténation, interface
ouverte, et un cas où le point fixe doit repasser sur un appelant.

`Threads` sert à C-12 (ADR-057) : `ThreadLocal`, méthode `synchronized`, `Object.wait`,
et le confinement dérivé — classes de premier niveau du même fichier, hors de tout nid :
champ public mutable (`Counter`, et `CounterChild` qui en hérite), champ final
(`Frozen`), champ privé écrit hors constructeur (`Mutating`), écrit dans une méthode
synchronisée (`Guarded`), écrit seulement par le constructeur (`CtorOnly`) ; et
`Threads$InnerPrivate`, le même cas que `CtorOnly` mais dans un nid.

`Chance` sert à C-13 (ADR-058) : une méthode par source de non-déterminisme
(`Random.nextInt`, `System.nanoTime`, `System.identityHashCode`, `HashMap.keySet`,
`File.exists`, `Lock.lock`, `Method.invoke`, appel d'une méthode `native`), et des
méthodes sans source : arithmétique entière en lecture seule, `dadd`, écriture d'un
statique. Elle sert aussi aux rappels possibles de C-10 (ADR-060) : `first` prend un
tableau, `doubled` est désignée par une référence de méthode de sa propre classe.

`audit` rassemble les régressions des constats d'audit de l'analyseur, hors des autres
répertoires pour que leurs décomptes ne bougent pas (`rfx-analyzer/tests/audit.rs`) :
`Containers`, une référence rangée dans un conteneur local puis relue et publiée ;
`Bound`, des références de méthode liées (`this::m`, handles `REF_invokeVirtual` et
`REF_invokeInterface`) ; `Synced`, des méthodes `ACC_SYNCHRONIZED` ; `Inits`, des
initialisations statiques implicites (`new`, `getstatic`, `putstatic`, `invokestatic`,
références de méthode, super-classe, super-interface) ; `Condy`, des `ldc` de `CONSTANT_Dynamic` et une concaténation à
argument statique dynamique. javac ne sait pas produire ces constantes : `Condy` est
écrite par `src/generator/CondyGenerator.java` avec l'ASM interne du JDK 17, qui vérifie
aussi sur la JVM que chaque méthode exécute l'amorçage :

```bash
javac -encoding UTF-8 --add-exports java.base/jdk.internal.org.objectweb.asm=ALL-UNNAMED \
    -d "$OUT" src/generator/CondyGenerator.java
java --add-exports java.base/jdk.internal.org.objectweb.asm=ALL-UNNAMED \
    -cp "$OUT" generator.CondyGenerator classes
```

`audit` couvre aussi (ADR-113) : `Caught`, une exception levée puis rattrapée sur place ;
`Widened`, plus de sources que la borne n'en garde, et un paramètre rangé à deux niveaux
dans un objet rendu ; `Confinement`, des champs privés écrits sans le bon verrou. `Caught`
s'appuie sur `src/stubs/java/lang/Throwable.java`, un **bouchon écrit pour ce projet**
dont le constructeur ne publie pas `this` ; aucun code du JDK n'y est repris.

`Skips` sert à l’ADR-114 : des initialiseurs qu’une unité déjà inconnue n’explore pas, et
qu’une unité connue garde (`rfx-analyzer/tests/initializers.rs`).

`corpus` est le corpus annoté de C-11 (T-204, ADR-071) : 150 méthodes en sept familles,
chacune portant sa vérité (`@W.<Domaine>`, les domaines qu'elle écrit réellement). Les
classes de `src/net/minecraft/...` sont des **bouchons de quelques lignes écrits pour ce
projet** : seul leur nom compte, celui d'une classe d'ancrage de la table des domaines.
Aucun code de Minecraft n'y est repris. Le corpus ne se modifie que pour corriger une
annotation fausse, consignée dans l'ADR-071.

