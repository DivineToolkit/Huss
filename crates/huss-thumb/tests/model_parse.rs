use huss_thumb::model::Model;

#[test]
fn bundled_models_round_trip() {
    for g in ["thumbnail", "thumbnail-deadlock"] {
        let p = format!("{}/../../templates/{g}/model.json", env!("CARGO_MANIFEST_DIR"));
        let s = std::fs::read_to_string(&p).unwrap();
        let m: Model = serde_json::from_str(&s).unwrap();
        let back: serde_json::Value = serde_json::to_value(&m).unwrap();
        let orig: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert!(huss_thumb::json_eq(&orig, &back), "{g} model changes when read and written");
    }
}
