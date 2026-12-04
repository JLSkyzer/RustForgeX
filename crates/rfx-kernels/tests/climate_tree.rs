//! Preuve du noyau de recherche de biome contre l'arbre reel du jeu (ADR-082).
//!
//! `fixtures/climate_tree.bin` : produit par `tools/kernel-reference/ReferenceClimateTree.java`
//! (mode `synth` : parametres tires au sort, arbre construit et interroge par le jeu).
//! Format (gros-boutiste) : `i32` magique, `i32` nombre de noeuds ; par noeud quatorze `i64`
//! (`[min, max]` des sept dimensions), `i32` premier enfant, `i32` nombre d'enfants, `i32`
//! valeur ; `i32` requetes ; par requete six `i64`, `i32` feuille trouvee, `i32` valeur.

use rfx_kernels::climate_tree::{ClimateTree, Node, TreeError, DIMENSIONS};

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let slice = &self.bytes[self.at..self.at + N];
        self.at += N;
        slice.try_into().expect("taille exacte")
    }
    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take())
    }
    fn i64(&mut self) -> i64 {
        i64::from_be_bytes(self.take())
    }
}

fn load() -> (ClimateTree, Vec<([i64; DIMENSIONS], u32)>) {
    let mut r = Reader {
        bytes: include_bytes!("fixtures/climate_tree.bin"),
        at: 0,
    };
    assert_eq!(r.u32(), 0x5246_5843, "fichier de reference inattendu");
    let nodes = (0..r.u32())
        .map(|_| {
            let mut bounds = [[0; 2]; DIMENSIONS];
            for pair in &mut bounds {
                *pair = [r.i64(), r.i64()];
            }
            let first_child = r.u32();
            let child_count = r.u32();
            let _value = r.u32();
            Node {
                bounds,
                first_child,
                child_count,
            }
        })
        .collect();
    let queries = (0..r.u32())
        .map(|_| {
            let mut point = [0; DIMENSIONS];
            for slot in point.iter_mut().take(6) {
                *slot = r.i64();
            }
            let leaf = r.u32();
            let _value = r.u32();
            (point, leaf)
        })
        .collect();
    assert_eq!(r.at, r.bytes.len(), "fichier de reference lu en entier");
    (ClimateTree::new(nodes).expect("arbre du jeu"), queries)
}

#[test]
fn every_query_finds_the_leaf_the_game_found() {
    let (tree, queries) = load();
    assert!(queries.len() >= 4000);
    let mut last = None;
    for (rank, (point, expected)) in queries.iter().enumerate() {
        last = tree.search(point, last);
        assert_eq!(last, Some(*expected), "requete {rank} : {point:?}");
    }
}

#[test]
fn a_batch_gives_the_same_leaves() {
    let (tree, queries) = load();
    let points: Vec<_> = queries.iter().map(|q| q.0).collect();
    let mut out = vec![0; points.len()];
    let mut last = None;
    tree.search_batch(&points, &mut last, &mut out);
    assert!(out.iter().zip(&queries).all(|(leaf, q)| *leaf == q.1));
    assert_eq!(last, queries.last().map(|q| q.1));
}

/// La reference couvre bien les egalites : hors des requetes extremes, ou les distances
/// debordent, la derniere feuille change certaines reponses. Un noyau sans cet etat serait
/// faux.
#[test]
fn the_previous_leaf_decides_ties() {
    let (tree, queries) = load();
    let differing = queries
        .iter()
        .filter(|(point, _)| point.iter().all(|v| v.unsigned_abs() < 1 << 20))
        .filter(|(point, expected)| tree.search(point, None) != Some(*expected))
        .count();
    println!("{differing} reponses dependent de la requete precedente");
    assert!(differing >= 100);
}

/// Un noeud de boite vide : seule la structure compte ici.
fn node(first_child: u32, child_count: u32) -> Node {
    Node {
        bounds: [[0, 0]; DIMENSIONS],
        first_child,
        child_count,
    }
}

#[test]
fn a_broken_structure_is_refused() {
    assert_eq!(ClimateTree::new(Vec::new()), Err(TreeError::Empty));
    assert_eq!(
        ClimateTree::new(vec![node(0, 1)]),
        Err(TreeError::BadChildren)
    );
    assert_eq!(
        ClimateTree::new(vec![node(1, 2), node(0, 0)]),
        Err(TreeError::BadChildren)
    );
    let mut chain = Vec::new();
    for next in 1..80 {
        chain.push(node(next, 1));
    }
    chain.push(node(0, 0));
    assert_eq!(ClimateTree::new(chain), Err(TreeError::TooDeep));
}
