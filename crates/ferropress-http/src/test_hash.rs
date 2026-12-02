//! Password hashes for seeding test users.
//!
//! argon2id is deliberately expensive, and a test seeding a user only needs a valid PHC hash
//! of the password it later logs in with, not a fresh salt each time. The passwords the tests
//! seed have their hashes checked in below, made by `ferropress_auth::hash_password` (argon2id
//! at the production cost); any other password is hashed on first use and reused within the
//! process. Logins still run a real argon2 verify against a real hash.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ferropress_auth::hash_password;

/// `(password, its argon2id PHC hash)` for every password the tests seed.
const FIXTURE_HASHES: &[(&str, &str)] = &[
    (
        "hunter2hunter2",
        "$argon2id$v=19$m=19456,t=2,p=1$jYlTWBqXVuOQijKN1CgbSQ$/S4qKMHdEb4EwSjLZAgalPCTtrFQuUlhDrwsZCWq+R4",
    ),
    (
        "passwordpassword",
        "$argon2id$v=19$m=19456,t=2,p=1$Pdh2MDnRoEokVYyFDay2zQ$ksyESmcLFF/ZH1bCWdB3PWJTAtLFNoxkqPiTKL7wn10",
    ),
    (
        "pw-boss-1234",
        "$argon2id$v=19$m=19456,t=2,p=1$UaPbnYH+f/xqnWM+/QU2ag$ySHBbqsdlthVr2YVdKBZRcv7Oq+5SOQJaUrccidXCgk",
    ),
    (
        "pw-contrib-12",
        "$argon2id$v=19$m=19456,t=2,p=1$5EPCyY5bYqxSpxrS1Qp9oA$OjHozZb1jzNJdUoNlqUvR3frEjFPVcovvcoTKiRvLcM",
    ),
    (
        "correct horse battery staple",
        "$argon2id$v=19$m=19456,t=2,p=1$u4Utn2nHmBdl18C4KXUlgg$qOCuhqZeHjVtRHdmL9myNsRyCuvFpZ7wCbfpVA/eGY8",
    ),
];

/// An argon2id hash of `password` to store on a seeded user.
pub(crate) fn seeded_hash(password: &str) -> String {
    if let Some((_, hash)) = FIXTURE_HASHES.iter().find(|(pw, _)| *pw == password) {
        return (*hash).to_owned();
    }
    static HASHED: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let mut hashed = HASHED
        .get_or_init(Default::default)
        .lock()
        .expect("seeded hash table");
    hashed
        .entry(password.to_owned())
        .or_insert_with(|| hash_password(password).expect("hash a seeded password"))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each checked-in hash verifies its own password and no other, and carries the cost
    /// `hash_password` uses today: a seeded user logs in with exactly the password the test
    /// means, against a hash like the one a real account would hold.
    #[test]
    fn fixture_hashes_verify_their_own_password_only() {
        let fresh = hash_password("any password").expect("hash");
        // `$argon2id$v=19$m=…,t=…,p=…$salt$hash`: everything before the salt.
        let params = |phc: &str| phc.rsplitn(3, '$').nth(2).map(str::to_owned);
        for (password, hash) in FIXTURE_HASHES {
            assert_eq!(
                params(hash),
                params(&fresh),
                "fixture hash for {password:?} is not at the current hash_password cost; regenerate it"
            );
            assert!(
                ferropress_auth::verify_password(hash, password),
                "fixture hash for {password:?} does not verify"
            );
            assert!(!ferropress_auth::verify_password(hash, "not the password"));
        }
    }
}
