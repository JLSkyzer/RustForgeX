//! Recherche de biome dans l'arbre climatique : `Climate.RTree.search` (ADR-082).
//!
//! Maturite : `EXPERIMENTAL`, jamais active. Verifie contre l'arbre reel du jeu
//! (`tests/climate_tree.rs`, sorties de `tools/kernel-reference/ReferenceClimateTree.java`).
//!
//! Le calcul est entier : sept dimensions, distance a un intervalle, somme des carres, avec les
//! debordements de `long` de Java. La recherche part de la **derniere feuille trouvee** : a
//! egalite de distance, elle l'emporte sur toute autre. Le resultat depend donc de la suite des
//! requetes ; cet etat est explicite ici, a la charge de l'appelant.

/// Nombre de dimensions d'un point climatique : six parametres et le decalage.
pub const DIMENSIONS: usize = 7;

/// Profondeur maximale acceptee : la recherche est recursive.
const MAX_DEPTH: u32 = 64;

/// Un noeud : sa boite, et soit ses enfants (consecutifs), soit sa valeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    /// `[min, max]` par dimension.
    pub bounds: [[i64; 2]; DIMENSIONS],
    /// Premier enfant ; sans objet pour une feuille.
    pub first_child: u32,
    /// Nombre d'enfants ; zero pour une feuille.
    pub child_count: u32,
}

/// Pourquoi un arbre est refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeError {
    /// Aucun noeud.
    Empty,
    /// Les enfants d'un noeud ne sont pas apres lui, ou sortent du tableau.
    BadChildren,
    /// Plus profond que la borne acceptee.
    TooDeep,
}

/// Un arbre climatique, racine en tete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClimateTree {
    nodes: Vec<Node>,
}

impl ClimateTree {
    /// Arbre de ces noeuds.
    ///
    /// # Errors
    ///
    /// Voir [`TreeError`] : la structure acceptee garantit une recherche finie et dans les
    /// bornes du tableau.
    pub fn new(nodes: Vec<Node>) -> Result<Self, TreeError> {
        if nodes.is_empty() {
            return Err(TreeError::Empty);
        }
        // Les enfants suivent leur parent : en remontant, leurs profondeurs sont connues.
        let mut depth = vec![0_u32; nodes.len()];
        for (index, node) in nodes.iter().enumerate().rev() {
            if node.child_count == 0 {
                continue;
            }
            let first = node.first_child as usize;
            let end = first
                .checked_add(node.child_count as usize)
                .ok_or(TreeError::BadChildren)?;
            if first <= index || end > nodes.len() {
                return Err(TreeError::BadChildren);
            }
            let deepest = depth[first..end].iter().copied().max().unwrap_or(0);
            if deepest >= MAX_DEPTH {
                return Err(TreeError::TooDeep);
            }
            depth[index] = deepest + 1;
        }
        Ok(Self { nodes })
    }

    /// Feuille la plus proche de `point`, `last` etant la feuille trouvee a la requete
    /// precedente. `None` seulement si aucune distance n'est inferieure a `i64::MAX`.
    #[must_use]
    pub fn search(&self, point: &[i64; DIMENSIONS], last: Option<u32>) -> Option<u32> {
        let last = last.filter(|&leaf| (leaf as usize) < self.nodes.len());
        if self.nodes[0].child_count == 0 {
            return Some(0);
        }
        let best = last.map_or(i64::MAX, |leaf| self.distance(leaf, point));
        self.descend(0, point, last, best).0
    }

    /// Requetes en suite : chaque resultat sert de depart a la suivante, comme dans le jeu.
    /// S'arrete au plus court des deux tampons.
    pub fn search_batch(
        &self,
        points: &[[i64; DIMENSIONS]],
        last: &mut Option<u32>,
        out: &mut [u32],
    ) {
        for (point, slot) in points.iter().zip(out) {
            *last = self.search(point, *last);
            *slot = last.unwrap_or(u32::MAX);
        }
    }

    /// Parcours d'un noeud interne. `best` est la distance de `leaf` : la porter evite de la
    /// recalculer a chaque niveau, sans changer aucune comparaison.
    fn descend(
        &self,
        index: u32,
        point: &[i64; DIMENSIONS],
        mut leaf: Option<u32>,
        mut best: i64,
    ) -> (Option<u32>, i64) {
        let node = &self.nodes[index as usize];
        for child in node.first_child..node.first_child + node.child_count {
            let near = self.distance(child, point);
            if best <= near {
                continue;
            }
            if self.nodes[child as usize].child_count == 0 {
                leaf = Some(child);
                best = near;
            } else {
                // Le sous-arbre ne rend une autre feuille que strictement plus proche.
                let (found, distance) = self.descend(child, point, leaf, best);
                if best > distance {
                    leaf = found;
                    best = distance;
                }
            }
        }
        (leaf, best)
    }

    fn distance(&self, index: u32, point: &[i64; DIMENSIONS]) -> i64 {
        let bounds = &self.nodes[index as usize].bounds;
        let mut sum = 0_i64;
        for (&[min, max], &value) in bounds.iter().zip(point) {
            let above = value.wrapping_sub(max);
            let gap = if above > 0 {
                above
            } else {
                min.wrapping_sub(value).max(0)
            };
            sum = sum.wrapping_add(gap.wrapping_mul(gap));
        }
        sum
    }
}
