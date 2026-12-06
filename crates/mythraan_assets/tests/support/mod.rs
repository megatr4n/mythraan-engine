pub(crate) const FIXTURE: &[u8] = include_bytes!("../data/asymmetric.glb");

pub(crate) fn fixture_parts() -> (&'static str, &'static [u8]) {
    let json_len = u32::from_le_bytes(FIXTURE[12..16].try_into().unwrap()) as usize;
    let binary_header = 20 + json_len;
    (
        std::str::from_utf8(&FIXTURE[20..binary_header])
            .unwrap()
            .trim_end(),
        &FIXTURE[binary_header + 8..][..99],
    )
}

pub(crate) fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut bytes = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
    for (tag, data, padding) in [(b"JSON", json.as_bytes(), b' '), (b"BIN\0", bin, 0)] {
        let padded = data.len().next_multiple_of(4);
        bytes.extend(u32::try_from(padded).unwrap().to_le_bytes());
        bytes.extend(tag);
        bytes.extend(data);
        bytes.resize(bytes.len() + padded - data.len(), padding);
    }
    let length = u32::try_from(bytes.len()).unwrap();
    bytes[8..12].copy_from_slice(&length.to_le_bytes());
    bytes
}

pub(crate) fn node_json(json: &str, fields: &str) -> String {
    let original = "\"nodes\":[{\"mesh\":0}]";
    assert!(json.contains(original));
    json.replace(original, &format!("\"nodes\":[{{\"mesh\":0,{fields}}}]"))
}

pub(crate) fn with_node(fields: &str) -> Vec<u8> {
    let (json, data) = fixture_parts();
    glb(&node_json(json, fields), data)
}

pub(crate) fn scene_fixture(scenes: &str, nodes: &str) -> String {
    let (json, _) = fixture_parts();
    json.replace(
        "\"scenes\":[{\"nodes\":[0]}]",
        &format!("\"scenes\":[{scenes}]"),
    )
    .replace("\"nodes\":[{\"mesh\":0}]", &format!("\"nodes\":[{nodes}]"))
}
