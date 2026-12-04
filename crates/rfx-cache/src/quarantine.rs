//! C-33 et C-48 : les quarantaines, gardees d'une partie a l'autre dans
//! `compatibility.db`.
//!
//! Cahier des charges : PARTIE 4.17 (DM-17, R-223, R-224), PARTIE 5.31 (R-551). Test :
//! T-391. Decision : ADR-095. Maturite : `EXPERIMENTAL`, appele par personne : aucune
//! strategie n'est encore deportee, aucun incident ne peut donc naitre.
//!
//! ```text
//! magic           8 octets     "RFX-CDB\0"
//! schema_version  u32 LE       SCHEMA_VERSION
//! fp_len          u32 LE       longueur de l'empreinte encodee
//! fingerprint     fp_len       empreinte d'environnement, CBOR
//! payload_len     u64 LE
//! checksum        u64 LE       xxh3-64 du contenu
//! payload         payload_len  tableau CBOR de couples (unite, ses quarantaines)
//! ```
//!
//! Un fichier ecrit dans un autre environnement est ignore : tout changement d'empreinte
//! leve les quarantaines (R-551). Un fichier illisible est mis de cote en `.bak`, jamais
//! lu en partie (R-223).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use rfx_model::{Fingerprint, Quarantine, WorkId};
use xxhash_rust::xxh3::xxh3_64;

use crate::file::{Cursor, DecodeError};
use crate::fs::FileSystem;
use crate::store::backup_path;

/// Nom du fichier (PARTIE 4.18).
pub const FILE_NAME: &str = "compatibility.db";

/// Signature du fichier.
pub const MAGIC: [u8; 8] = *b"RFX-CDB\0";

/// Version du schema. Un autre numero met le fichier de cote.
pub const SCHEMA_VERSION: u32 = 1;

/// Unites en quarantaine gardees au plus (R-225) : le nombre d'unites que le profileur
/// suit par defaut.
pub const MAX_WORKS: usize = 20_000;

/// Les quarantaines connues, par unite ; au plus une par motif.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Quarantines {
    works: BTreeMap<WorkId, Vec<Quarantine>>,
    evictions: u64,
}

/// Issue d'une relecture.
#[derive(Debug)]
pub enum LoadedQuarantines {
    /// Aucun fichier.
    Missing,
    /// Ecrit dans un autre environnement : les quarantaines qu'il porte sont levees.
    EnvironmentChanged,
    /// Illisible : renomme en `.bak`.
    SetAside {
        /// Ce qui l'a rendu illisible.
        reason: DecodeError,
        /// Ou il a ete mis de cote.
        backup: PathBuf,
    },
    /// Relu.
    Loaded(Quarantines),
}

impl Quarantines {
    /// Aucune quarantaine.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Met `work` en quarantaine. Une quarantaine de meme motif est remplacee.
    ///
    /// Au-dela de [`MAX_WORKS`] unites, celle dont l'incident le plus recent est le plus
    /// ancien est oubliee, et comptee ([`Self::evictions`]).
    pub fn insert(&mut self, work: WorkId, quarantine: Quarantine) {
        let list = self.works.entry(work).or_default();
        match list.iter_mut().find(|q| q.reason == quarantine.reason) {
            Some(known) => *known = quarantine,
            None => list.push(quarantine),
        }
        while self.works.len() > MAX_WORKS {
            let oldest = self
                .works
                .iter()
                .filter(|(id, _)| **id != work)
                .min_by_key(|(_, list)| list.iter().map(|q| q.since_unix_secs).max())
                .map(|(id, _)| *id);
            let Some(oldest) = oldest else { break };
            self.works.remove(&oldest);
            self.evictions = self.evictions.saturating_add(1);
        }
    }

    /// Les quarantaines de `work`, actives ou non : le moteur de compatibilite juge
    /// d'apres l'empreinte courante.
    #[must_use]
    pub fn of(&self, work: WorkId) -> &[Quarantine] {
        self.works.get(&work).map_or(&[], Vec::as_slice)
    }

    /// Leve les quarantaines de `work` sur demande de l'utilisateur (R-551). Rend `true`
    /// s'il y en avait.
    pub fn lift(&mut self, work: WorkId) -> bool {
        self.works.remove(&work).is_some()
    }

    /// Unites en quarantaine.
    #[must_use]
    pub fn len(&self) -> usize {
        self.works.len()
    }

    /// `true` sans aucune quarantaine.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.works.is_empty()
    }

    /// Unites oubliees faute de place.
    #[must_use]
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Encode le fichier pour l'environnement `environment`.
    ///
    /// # Errors
    ///
    /// Le message de l'encodeur CBOR, s'il echoue.
    pub fn encode(&self, environment: &Fingerprint) -> Result<Vec<u8>, String> {
        let fp = rfx_model::to_cbor(&environment.environment()).map_err(|e| e.to_string())?;
        let works: Vec<(&WorkId, &Vec<Quarantine>)> = self.works.iter().collect();
        let payload = rfx_model::to_cbor(&works).map_err(|e| e.to_string())?;
        let fp_len = u32::try_from(fp.len()).map_err(|e| e.to_string())?;
        let mut bytes = Vec::with_capacity(32 + fp.len() + payload.len());
        bytes.extend_from_slice(&MAGIC);
        bytes.extend_from_slice(&SCHEMA_VERSION.to_le_bytes());
        bytes.extend_from_slice(&fp_len.to_le_bytes());
        bytes.extend_from_slice(&fp);
        bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&xxh3_64(&payload).to_le_bytes());
        bytes.extend_from_slice(&payload);
        Ok(bytes)
    }

    /// Ecrit le fichier, atomiquement (R-224). Jamais depuis le fil du jeu.
    ///
    /// # Errors
    ///
    /// L'erreur du systeme ; le fichier precedent est alors intact.
    pub fn save(
        &self,
        fs: &dyn FileSystem,
        path: &Path,
        environment: &Fingerprint,
    ) -> io::Result<()> {
        let bytes = self.encode(environment).map_err(io::Error::other)?;
        fs.write_atomic(path, &bytes)
    }
}

/// L'empreinte de l'en-tete, et le contenu verifie.
fn open(bytes: &[u8]) -> Result<(Fingerprint, &[u8]), DecodeError> {
    let mut cursor = Cursor { bytes, at: 0 };
    if cursor
        .take(MAGIC.len())
        .map_err(|_| DecodeError::BadMagic)?
        != MAGIC
    {
        return Err(DecodeError::BadMagic);
    }
    let schema = cursor.u32()?;
    if schema != SCHEMA_VERSION {
        return Err(DecodeError::UnknownSchema(schema));
    }
    let fp_len = cursor.u32()? as usize;
    let fp = rfx_model::from_cbor(cursor.take(fp_len)?)
        .map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let payload_len = cursor.len()?;
    let checksum = cursor.u64()?;
    let payload = cursor.take(payload_len)?;
    if cursor.at != bytes.len() {
        return Err(DecodeError::Malformed("octets en trop".to_owned()));
    }
    if xxh3_64(payload) != checksum {
        return Err(DecodeError::ChecksumMismatch);
    }
    Ok((fp, payload))
}

/// Decode un fichier complet.
///
/// # Errors
///
/// [`DecodeError`] si le fichier est invalide, tronque ou altere.
pub fn decode(bytes: &[u8]) -> Result<(Fingerprint, Quarantines), DecodeError> {
    let (fingerprint, payload) = open(bytes)?;
    let works: Vec<(WorkId, Vec<Quarantine>)> =
        rfx_model::from_cbor(payload).map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let mut quarantines = Quarantines::new();
    for (work, list) in works {
        for quarantine in list {
            quarantines.insert(work, quarantine);
        }
    }
    Ok((fingerprint, quarantines))
}

/// Relit `path` pour l'environnement courant. Jamais depuis le fil du jeu.
///
/// # Errors
///
/// Une erreur du systeme autre que l'absence du fichier, ou l'echec de la mise de cote.
pub fn load(
    fs: &dyn FileSystem,
    path: &Path,
    environment: &Fingerprint,
) -> io::Result<LoadedQuarantines> {
    let bytes = match fs.read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(LoadedQuarantines::Missing)
        }
        Err(error) => return Err(error),
    };
    match decode(&bytes) {
        Ok((written, quarantines)) => Ok(if written.same_environment(environment) {
            LoadedQuarantines::Loaded(quarantines)
        } else {
            LoadedQuarantines::EnvironmentChanged
        }),
        Err(reason) => {
            let backup = backup_path(path);
            fs.rename(path, &backup)?;
            Ok(LoadedQuarantines::SetAside { reason, backup })
        }
    }
}

#[cfg(test)]
mod tests {
    use rfx_model::{QuarantineReason, Verdict};

    use super::*;

    fn quarantine(reason: QuarantineReason, since: u64) -> Quarantine {
        Quarantine {
            verdict: Verdict::ForceJava,
            reason,
            since_unix_secs: since,
            fingerprint: Fingerprint {
                mod_set_hash: 7,
                bytecode_hash: since,
                ..Fingerprint::default()
            },
        }
    }

    fn sample() -> Quarantines {
        let mut q = Quarantines::new();
        q.insert(WorkId(u64::MAX), quarantine(QuarantineReason::Panic, 10));
        q.insert(WorkId(3), quarantine(QuarantineReason::Mismatch, 20));
        q.insert(WorkId(3), quarantine(QuarantineReason::Rollback, 30));
        q
    }

    #[test]
    fn one_quarantine_per_reason_and_lifting_on_request() {
        let mut q = sample();
        assert_eq!(q.len(), 2);
        assert_eq!(q.of(WorkId(3)).len(), 2);
        q.insert(WorkId(3), quarantine(QuarantineReason::Mismatch, 40));
        assert_eq!(q.of(WorkId(3)).len(), 2, "meme motif : remplacee");
        assert!(q.of(WorkId(3)).iter().any(|x| x.since_unix_secs == 40));
        assert!(q.lift(WorkId(3)));
        assert!(!q.lift(WorkId(3)));
        assert!(q.of(WorkId(3)).is_empty());
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn the_oldest_unit_is_forgotten_beyond_the_bound() {
        let mut q = Quarantines::new();
        for i in 0..MAX_WORKS as u64 {
            q.insert(WorkId(i), quarantine(QuarantineReason::Panic, 1_000 + i));
        }
        assert_eq!((q.len(), q.evictions()), (MAX_WORKS, 0));
        // La nouvelle venue reste meme si son incident est date d'avant tous les autres.
        q.insert(WorkId(u64::MAX), quarantine(QuarantineReason::Panic, 1));
        assert_eq!((q.len(), q.evictions()), (MAX_WORKS, 1));
        assert!(q.of(WorkId(0)).is_empty());
        assert_eq!(q.of(WorkId(u64::MAX)).len(), 1);
    }

    #[test]
    fn the_file_round_trips_and_damage_is_never_read_in_part() {
        let environment = Fingerprint {
            mod_set_hash: 7,
            ..Fingerprint::default()
        };
        let written = sample();
        let bytes = written.encode(&environment).unwrap();
        let (fp, read) = decode(&bytes).unwrap();
        assert_eq!(fp, environment);
        assert_eq!(read, written);

        for at in 0..bytes.len() {
            assert!(decode(&bytes[..at]).is_err(), "tronque a {at}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode(&longer).is_err());
        let mut altered = bytes.clone();
        *altered.last_mut().unwrap() ^= 1;
        assert_eq!(decode(&altered), Err(DecodeError::ChecksumMismatch));
        let mut future = bytes;
        future[8] = 2;
        assert_eq!(decode(&future), Err(DecodeError::UnknownSchema(2)));
        assert_eq!(decode(b"RFX-WDB\0"), Err(DecodeError::BadMagic));
    }
}
