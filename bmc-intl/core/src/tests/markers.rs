// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

use super::*;

#[test]
fn a_pack_not_listing_every_marker_is_refused_with_how_to_re_cut_it() {
    let without_symbols = packs::MARKERS.replace("DecimalSymbolsV1\n", "");
    let with_symbols_renamed = packs::MARKERS.replace("DecimalSymbolsV1\n", "DecimalSymbolsV2\n");
    let without_two = without_symbols.replace("ListUnitV1\n", "");
    for (markers, found) in [
        (None, "it has no `cldr.markers`"),
        (
            Some(without_symbols.as_str()),
            "its `cldr.markers` lacks DecimalSymbolsV1;",
        ),
        (
            Some(with_symbols_renamed.as_str()),
            "its `cldr.markers` lacks DecimalSymbolsV1;",
        ),
        (
            Some(without_two.as_str()),
            "its `cldr.markers` lacks DecimalSymbolsV1 and 1 more;",
        ),
    ] {
        let root = Root::new();
        root.write_bytes("es-MX", "cldr.postcard", &fixture_blob("es-MX"));
        if let Some(markers) = markers {
            root.write("es-MX", "cldr.markers", markers);
        }
        let (translations, report) = Translations::read(&[root.path()]);
        assert_eq!(translations.languages(), offered(&[]), "{report}");
        let [(language, reason)] = report.refused.as_slice() else {
            panic!("one refusal: {report}");
        };
        assert_eq!(language.tag(), "es-MX");
        let blob = root.path().join("es-MX").join("cldr.postcard");
        assert!(
            reason.starts_with(&format!("{}: {found}", blob.display())),
            "{reason}"
        );
        assert!(reason.contains("just intl::pack-data"), "{reason}");
    }
}

#[test]
fn a_pack_stale_in_every_root_is_refused_naming_each_blob_once() {
    let (first, second) = (Root::new(), Root::new());
    first.write_bytes("es-MX", "cldr.postcard", &fixture_blob("es-MX"));
    second
        .write_bytes("es-MX", "cldr.postcard", &fixture_blob("es-MX"))
        .write(
            "es-MX",
            "cldr.markers",
            &packs::MARKERS.replace("DecimalSymbolsV1\n", ""),
        );
    let (_, report) = Translations::read(&[first.path(), second.path()]);
    let [(_, reason)] = report.refused.as_slice() else {
        panic!("one refusal: {report}");
    };
    let blob = |root: &Root| root.path().join("es-MX").join("cldr.postcard");
    assert!(
        reason.starts_with(&format!(
            "{} (it has no `cldr.markers`) and {} (its `cldr.markers` lacks DecimalSymbolsV1); ",
            blob(&first).display(),
            blob(&second).display(),
        )),
        "{reason}"
    );
    assert_eq!(reason.matches("re-cut").count(), 1, "{reason}");
}

#[test]
fn a_stale_pseudo_locale_pack_is_told_to_copy_englishs_data_again() {
    let root = Root::new();
    root.write_bytes("en-XA", "cldr.postcard", &base_blob());
    let (_, report) = Translations::read(&[root.path()]);
    let [(language, reason)] = report.refused.as_slice() else {
        panic!("one refusal: {report}");
    };
    assert_eq!(*language, Language::EN_XA);
    assert!(
        reason.contains("just intl::cldr-data") && !reason.contains("pack-data"),
        "{reason}"
    );
}

#[test]
fn a_later_roots_stale_blob_is_passed_over_and_its_translations_still_taken() -> R {
    let current = Root::new();
    current.cldr("es-MX", &fixture_blob("es-MX"));
    // English's alone: were it taken, the load would refuse es-MX for formatting with root's data.
    let stale = Root::new();
    stale
        .write_bytes("es-MX", "cldr.postcard", &base_blob())
        .write(
            "es-MX",
            "system.json",
            &translator_file(&[("probe", "Probe", Some("Sonda"))]),
        );
    let (translations, report) = Translations::load(&[current.path(), stale.path()]);
    let es_mx = Language::parse("es-MX")?;
    assert_eq!(
        translations.languages(),
        offered(&[es_mx]),
        "the earlier root's blob is current: {report}"
    );
    assert!(report.refused.is_empty(), "{report}");
    let skipped = skipped(&report);
    assert!(
        skipped.contains("it has no `cldr.markers`") && skipped.contains("just intl::pack-data"),
        "{report}"
    );
    let intl = translations.formatter(es_mx);
    let probe = format_message!(intl, id: "probe", default_message: "Probe");
    assert_eq!(probe, "Sonda");
    Ok(())
}

#[test]
fn a_pack_listing_more_markers_than_this_application_reads_is_taken() -> R {
    let root = Root::new();
    root.write_bytes("es-MX", "cldr.postcard", &fixture_blob("es-MX"))
        .write(
            "es-MX",
            "cldr.markers",
            &format!("{}SomethingNewerV1\n", packs::MARKERS),
        );
    let (translations, report) = Translations::load(&[root.path()]);
    assert!(report.is_clean(), "{report}");
    let es_mx = Language::parse("es-MX")?;
    assert_eq!(translations.languages(), offered(&[es_mx]));
    assert_eq!(
        translations.formatter(es_mx).relative_time(
            5,
            TimeUnit::Hour,
            TimeWidth::Long,
            Direction::Past
        ),
        "hace 5 horas",
        "formatted with the pack's own blob"
    );
    Ok(())
}
