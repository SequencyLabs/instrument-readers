#![allow(clippy::unwrap_used)]

use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::{
    BadOrganization, Organization, Stamp, andi, jcamp_nmr, jcamp_nmr_2d, jcamp_spectrum,
};

fn origin() -> String {
    format!("Origin = #1 $a {}", "o".repeat(55))
}

fn owner() -> String {
    format!("Owner = #2 $b {}", "w".repeat(56))
}

fn stamp(origin: &str, owner: &str) -> Stamp {
    Stamp::new(
        ExportId::release_name(NameKind::Product, 0x57A3, &[NamePart::Serial(1)]),
        origin,
        owner,
    )
    .unwrap()
}

fn replaced(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let at = bytes
        .windows(from.len())
        .position(|w| w == from.as_bytes())
        .unwrap();
    [&bytes[..at], to.as_bytes(), &bytes[at + from.len()..]].concat()
}

fn only_the_given_origin_and_owner_pass<E>(
    files: &[Vec<u8>],
    self_check: fn(&[u8], &Stamp) -> Result<(), E>,
) {
    let (origin, owner) = (origin(), owner());
    let given = stamp(&origin, &owner);
    assert!(!files.is_empty());
    for bytes in files {
        assert!(self_check(bytes, &given).is_ok());
        for swapped in [
            replaced(bytes, &origin, &owner),
            replaced(bytes, &owner, &origin),
        ] {
            assert!(self_check(&swapped, &given).is_err());
        }
        for other in [
            stamp(&owner, &origin),
            stamp(&origin, "Someone Else"),
            stamp("Someone Else", &owner),
        ] {
            assert!(self_check(bytes, &other).is_err());
        }
    }
}

#[test]
fn an_organization_is_printable_ascii_of_at_most_70_characters_without_a_jcamp_marker() {
    for good in ["A", "Example Org", "a=b", "#1 $2", &origin(), &owner()] {
        assert_eq!(Organization::new(good).unwrap().as_str(), good);
    }
    for (bad, why) in [
        ("", BadOrganization::Empty),
        (&"x".repeat(71), BadOrganization::TooLong),
        ("a\nb", BadOrganization::NotPrintableAscii),
        ("a\tb", BadOrganization::NotPrintableAscii),
        ("Zh\u{e0}ng", BadOrganization::NotPrintableAscii),
        (" a", BadOrganization::EdgeSpace),
        ("a ", BadOrganization::EdgeSpace),
        ("a##b", BadOrganization::Marker),
        ("a$$b", BadOrganization::Marker),
    ] {
        assert_eq!(Organization::new(bad), Err(why), "{bad:?}");
        assert_eq!(
            Stamp::new(ExportId::release_name(NameKind::Product, 1, &[]), "A", bad),
            Err(why)
        );
    }
}

#[test]
fn every_writer_stamps_the_given_origin_and_owner_and_its_self_check_takes_no_other() {
    let given = stamp(&origin(), &owner());
    let nmr = jcamp_nmr::write(&super::jcamp_nmr_export::experiment(), &given).unwrap();
    only_the_given_origin_and_owner_pass(
        &nmr.into_iter().map(|f| f.bytes).collect::<Vec<_>>(),
        jcamp_nmr::self_check,
    );
    let nmr_2d = jcamp_nmr_2d::write(&super::jcamp_nmr_2d_export::experiment(), &given).unwrap();
    only_the_given_origin_and_owner_pass(
        &nmr_2d.into_iter().map(|f| f.bytes).collect::<Vec<_>>(),
        jcamp_nmr_2d::self_check,
    );
    let (_, spectrum) = &super::jcamp_spectrum_export::cases()[0];
    only_the_given_origin_and_owner_pass(
        &[jcamp_spectrum::write(spectrum, &given).unwrap()],
        jcamp_spectrum::self_check,
    );
    let (_, channel) = &super::andi_export::cases()[0];
    only_the_given_origin_and_owner_pass(
        &[andi::write(channel, &given).unwrap()],
        andi::self_check,
    );
}
