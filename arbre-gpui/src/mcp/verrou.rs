//! Verrou « un seul writer » sur la base, miroir exact du socle Python
//! (`scripts/outils_communs.py`) : fichier `<base>.verrou`, octet 0 verrouillé
//! en exclusif non bloquant via `LockFileEx`. Tant que le verrou est tenu,
//! les scripts Python qui utilisent le socle refusent d'écrire (et
//! réciproquement). Le verrou est relâché à la chute (Drop).

use std::fs::{File, OpenOptions};
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use anyhow::{Context, Result, bail};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, UnlockFileEx,
};
use windows_sys::Win32::System::IO::OVERLAPPED;

/// Verrou exclusif sur le fichier `<base>.verrou`.
pub struct Verrou {
    fichier: File,
}

impl Verrou {
    /// Prend le verrou ; erreur propre si un autre processus le tient déjà.
    pub fn prendre(base: &Path) -> Result<Self> {
        let chemin = format!("{}.verrou", base.display());
        let mut fichier = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&chemin)
            .with_context(|| format!("ouverture de {chemin}"))?;
        // Le socle Python garnit le fichier d'un octet (msvcrt ne verrouille
        // pas au-delà de la fin) : même précaution ici.
        if fichier.metadata()?.len() == 0 {
            use std::io::Write;
            fichier.write_all(b"\0")?;
        }
        // SAFETY : `fichier` est un handle valide ouvert en lecture/écriture ;
        // `chevauchement` est initialisé à zéro et vit le temps de l'appel.
        let succes = unsafe {
            let mut chevauchement: OVERLAPPED = std::mem::zeroed();
            LockFileEx(
                fichier.as_raw_handle() as HANDLE,
                LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                0,
                1,
                0,
                &mut chevauchement,
            )
        };
        if succes == 0 {
            bail!(
                "base déjà ouverte en écriture par un autre processus : {}",
                base.display()
            );
        }
        Ok(Self { fichier })
    }
}

impl Drop for Verrou {
    fn drop(&mut self) {
        // SAFETY : handle valide détenu par `self.fichier`, déverrouillage de
        // la même plage d'octets (0..1) verrouillée dans `prendre`. La fermeture
        // du handle est assurée par le Drop de `File`.
        unsafe {
            let mut chevauchement: OVERLAPPED = std::mem::zeroed();
            UnlockFileEx(
                self.fichier.as_raw_handle() as HANDLE,
                0,
                1,
                0,
                &mut chevauchement,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_jetable() -> std::path::PathBuf {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let chemin = std::env::temp_dir().join(format!(
            "arbre-verrou-test-{}-{uniques}.db",
            std::process::id()
        ));
        std::fs::File::create(&chemin).unwrap();
        chemin
    }

    #[test]
    fn verrou_exclusif_puis_relache() {
        let base = base_jetable();
        let premier = Verrou::prendre(&base).unwrap();
        // Seconde prise pendant que le premier tient : refus propre.
        assert!(Verrou::prendre(&base).is_err());
        drop(premier);
        // Après relâche, la prise réussit à nouveau.
        let second = Verrou::prendre(&base).unwrap();
        drop(second);
        let _ = std::fs::remove_file(&base);
        let _ = std::fs::remove_file(format!("{}.verrou", base.display()));
    }
}
