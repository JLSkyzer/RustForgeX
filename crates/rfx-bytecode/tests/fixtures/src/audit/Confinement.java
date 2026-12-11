package audit;

/** Confinement derive (C-12) : champs prives ecrits sans que rien ne les protege. */
public class Confinement {
}

/** Le constructeur ecrit le champ d'un autre objet, peut-etre deja partage. */
class Peer {
    private int count;

    Peer() {
    }

    Peer(Peer other) {
        other.count++;
    }

    int count() {
        return count;
    }
}

/** Une methode synchronisee sur l'instance ecrit un statique : deux instances courent. */
class Tally {
    private static int total;

    synchronized void add() {
        total++;
    }
}

/** Une methode synchronisee sur la classe ecrit le champ d'une instance. */
class Bumped {
    private int n;

    static synchronized void bump(Bumped other) {
        other.n++;
    }
}

/** Une methode synchronisee ecrit le champ d'un autre objet que celui qu'elle verrouille. */
class Gift {
    private int n;

    synchronized void give(Gift other) {
        other.n++;
    }
}

/** Temoin : chaque ecriture est faite sous le bon verrou, ou avant la publication. */
class Sound {
    private int n;
    private static int made;

    static {
        made = 1;
    }

    Sound() {
        n = 1;
    }

    synchronized void inc() {
        n++;
    }

    static synchronized void tick() {
        made++;
    }
}
