//! Lecture du fichier de `tools/kernel-reference/ReferenceClimateTree.java` (gros-boutiste) :
//! un arbre climatique réel du jeu, une suite de requêtes et les feuilles que le jeu a rendues.

use std::path::Path;

use rfx_kernels::climate_tree::{ClimateTree, Node, DIMENSIONS};

/// Magique « RFXC ».
const MAGIC: u32 = 0x5246_5843;

/// L'arbre, les requêtes dans l'ordre, et la feuille rendue pour chacune.
pub type Loaded = (ClimateTree, Vec<[i64; DIMENSIONS]>, Vec<u32>);

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (head, tail) = self
            .0
            .split_first_chunk::<N>()
            .ok_or_else(|| "fichier tronqué".to_string())?;
        self.0 = tail;
        Ok(*head)
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take()?))
    }
    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.take()?))
    }
}

/// Lit le fichier.
pub fn load(path: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{} : {e}", path.display()))?;
    let mut r = Reader(&bytes);
    if r.u32()? != MAGIC {
        return Err("ce n'est pas un fichier de ReferenceClimateTree".to_string());
    }
    let mut nodes = Vec::new();
    for _ in 0..r.u32()? {
        let mut bounds = [[0; 2]; DIMENSIONS];
        for pair in &mut bounds {
            *pair = [r.i64()?, r.i64()?];
        }
        let (first_child, child_count, _value) = (r.u32()?, r.u32()?, r.u32()?);
        nodes.push(Node {
            bounds,
            first_child,
            child_count,
        });
    }
    let tree = ClimateTree::new(nodes).map_err(|e| format!("arbre refusé : {e:?}"))?;
    let mut points = Vec::new();
    let mut leaves = Vec::new();
    for _ in 0..r.u32()? {
        let mut point = [0; DIMENSIONS];
        for slot in point.iter_mut().take(DIMENSIONS - 1) {
            *slot = r.i64()?;
        }
        points.push(point);
        leaves.push(r.u32()?);
        let _value = r.u32()?;
    }
    if points.is_empty() {
        return Err("aucune requête".to_string());
    }
    Ok((tree, points, leaves))
}
