//! Noyaux natifs ecrits a la main (voie A, ADR-081, ADR-082).
//!
//! Maturite : `EXPERIMENTAL`. **Rien n'appelle ces noyaux** : ni le runtime, ni le pont Java.
//! Ils existent pour etre prouves, hors jeu, bit a bit contre le code du jeu, avant que
//! l'on decide de les faire servir (la premiere transformation reelle exige l'accord de
//! Killian, T-316).
//!
//! Un noyau est une fonction **pure** : memes entrees, memes bits en sortie, aucune lecture
//! du monde, aucun etat global. Il est ecrit d'apres l'algorithme publie (bruit de Perlin
//! ameliore, Ken Perlin, 2002) et verifie contre les sorties du jeu reel, pas contre sa
//! lecture.

pub mod improved_noise;
pub mod perlin_noise;
