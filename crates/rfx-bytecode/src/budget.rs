//! Budget des recopies de chaines du reservoir (PARTIE 19.2).
//!
//! Chaque reference a une constante recopie son texte. Sans borne, le nombre de
//! references multiplie par la longueur d'une chaine croit comme le carre de la taille du
//! fichier : quelques centaines de kilooctets demandent des gigaoctets, et un echec
//! d'allocation abandonne le processus.
//!
//! Le total recopie par [`crate::ClassFile::parse`], augmente de ce que recopiera la
//! lecture du code de toutes les methodes, est borne lineairement par la taille du
//! fichier. Une classe au-dela est refusee : illisible, donc inconnue. Sur les classes
//! de Minecraft 1.20.1, de Forge 47.4.28 et de `java.base` (JDK 17), la plus exigeante
//! recopie 20,6 octets de chaines par octet de fichier (mesure du 2026-12-10).

use crate::ParseError;

/// Octets de chaines accordes a toute classe, quelle que soit sa taille.
const FLOOR: usize = 1 << 20;

/// Octets de chaines accordes par octet du fichier.
const PER_BYTE: usize = 64;

/// Octets de chaines qu'il reste permis de recopier.
pub(crate) struct Budget(usize);

impl Budget {
    pub(crate) fn for_class(len: usize) -> Self {
        Self(FLOOR.saturating_add(len.saturating_mul(PER_BYTE)))
    }

    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), ParseError> {
        self.0 = self
            .0
            .checked_sub(bytes)
            .ok_or(ParseError::Malformed("chaines recopiees hors budget"))?;
        Ok(())
    }

    /// Copie `text`, apres l'avoir decompte.
    pub(crate) fn copy(&mut self, text: &str) -> Result<String, ParseError> {
        self.charge(text.len())?;
        Ok(text.to_owned())
    }
}
