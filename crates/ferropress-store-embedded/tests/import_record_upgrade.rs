//! A store written by 0.9.0, whose `ImportRecord` had no `converter` or `lossy_codes`,
//! opened by this one: the open adds both fields, a record written before reads as the
//! oldest converter (version 0, no codes), and the importer can write them from then on.

use ferropress_core::import_records;
use ferropress_store_embedded::EmbeddedStore;
use rhypedb_engine::database::{Database, OpenOptions};
use rhypedb_engine::object::{FieldMap as DbFieldMap, Value as EngineValue};

/// The schema as 0.9.0 had it.
fn previous_sdl() -> String {
    let sdl = ferropress_schema_sdl::SCHEMA_SDL.replace(
        "    imported_at: DateTime\n    converter: u64\n    lossy_codes: String\n",
        "    imported_at: DateTime\n",
    );
    assert_ne!(
        sdl,
        ferropress_schema_sdl::SCHEMA_SDL,
        "the fields are in the SDL"
    );
    sdl
}

#[tokio::test]
async fn a_record_from_before_the_converter_fields_reads_as_version_0() {
    let dir = tempfile::tempdir().unwrap();
    {
        let schema = rhypedb_schema::parser::parse_schema(&previous_sdl()).unwrap();
        let db = Database::open_with_options(schema, dir.path(), OpenOptions::default()).unwrap();
        let mut fields = DbFieldMap::new();
        for (k, v) in [
            ("key", "wp:example.com:page:11"),
            ("source", "wp:example.com"),
            ("kind", "page"),
            ("target_type", "Page"),
            ("fingerprint", "f"),
            ("stamp", "s"),
        ] {
            fields.insert(k.to_owned(), EngineValue::String(v.to_owned()));
        }
        fields.insert("target_id".to_owned(), EngineValue::U64(7));
        db.create("ImportRecord", fields).unwrap();
    }

    let store = EmbeddedStore::open(dir.path()).unwrap();
    let records = import_records::load_source(&store, "wp:example.com")
        .await
        .unwrap();
    let mut record = records["wp:example.com:page:11"].clone();
    assert_eq!((record.converter, record.lossy_codes.len()), (0, 0));
    assert_eq!(record.target_id, 7);

    // The new fields take writes.
    record.converter = 1;
    record.lossy_codes = vec!["table_flattened".to_owned()];
    import_records::save(&store, record.clone()).await.unwrap();
    let again = import_records::load_source(&store, "wp:example.com")
        .await
        .unwrap();
    assert_eq!(again["wp:example.com:page:11"], record);
}
