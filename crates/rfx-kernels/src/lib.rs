//! Noyaux natifs ecrits a la main (voie A, ADR-081, ADR-082).
//!
//! Maturite : `EXPERIMENTAL`. **Rien n'appelle ces noyaux** : ni le runtime, ni le pont Java.
//! Ils existent pour etre prouves, hors jeu, bit a bit contre le code du jeu, avant que
//! l'on decide de les faire servir (la premiere transformation reelle exige l'accord de
//! Killian, T-316).
//!
//! Un noyau est une fonction **pure** : memes entrees, memes bits en sortie, aucune lecture
//! du monde, aucun etat global. Les noyaux de bruit sont ecrits d'apres l'algorithme publie
//! (bruit de Perlin ameliore, Ken Perlin, 2002) ; la recherche de biome (`climate_tree`) est un
//! parcours d'arbre avec elagage, reecrit apres lecture du bytecode du jeu pour en retrouver
//! l'ordre et les egalites. Dans les deux cas, c'est la sortie du jeu reel qui tranche.

pub mod climate_tree;
pub mod improved_noise;
pub mod perlin_noise;
