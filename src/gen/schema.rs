use super::{render::TypeCompat, Version};
use heck::ToUpperCamelCase;
use serde::{
    de::{MapAccess, Visitor},
    Deserialize, Deserializer,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    path::Path,
};

#[derive(Debug, Deserialize)]
pub(super) struct Document {
    #[serde(default)]
    pub definitions: BTreeMap<String, Schema>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Schema {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    #[serde(rename = "$ref")]
    pub reference: Option<String>,
    pub format: Option<String>,
    #[serde(rename = "enum")]
    pub variants: Option<Vec<String>>,
    pub description: Option<String>,
    pub default: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "ordered_properties")]
    pub properties: Vec<(String, Schema)>,
    #[serde(default)]
    pub required: BTreeSet<String>,
    pub items: Option<Box<Schema>>,
    pub min_length: Option<usize>,
    pub max_length: Option<usize>,
    pub min_items: Option<usize>,
    pub max_items: Option<usize>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub additional_properties: Option<bool>,
}

impl Schema {
    fn same_shape(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.reference == other.reference
            && self.format == other.format
            && self.variants == other.variants
            && self.default == other.default
            && self.required == other.required
            && self.min_length == other.min_length
            && self.max_length == other.max_length
            && self.min_items == other.min_items
            && self.max_items == other.max_items
            && self.minimum == other.minimum
            && self.maximum == other.maximum
            && self.additional_properties == other.additional_properties
            && self.properties.len() == other.properties.len()
            && self.properties.iter().zip(&other.properties).all(
                |((name, schema), (other_name, other_schema))| {
                    name == other_name && schema.same_shape(other_schema)
                },
            )
            && match (&self.items, &other.items) {
                (Some(items), Some(other_items)) => items.same_shape(other_items),
                (None, None) => true,
                _ => false,
            }
    }

    fn merge_descriptions(&mut self, other: Self) {
        if self.description.is_none() {
            self.description = other.description;
        }
        for ((_, field), (_, other_field)) in self.properties.iter_mut().zip(other.properties) {
            field.merge_descriptions(other_field);
        }
        if let (Some(items), Some(other_items)) = (&mut self.items, other.items) {
            items.merge_descriptions(*other_items);
        }
    }
}

// Keep declaration order without enabling serde_json's preserve_order feature for library users.
fn ordered_properties<'de, D>(deserializer: D) -> Result<Vec<(String, Schema)>, D::Error>
where
    D: Deserializer<'de>,
{
    struct Properties;

    impl<'de> Visitor<'de> for Properties {
        type Value = Vec<(String, Schema)>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an object containing schema properties")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut properties = Vec::new();
            while let Some(entry) = map.next_entry()? {
                properties.push(entry);
            }
            Ok(properties)
        }
    }

    deserializer.deserialize_map(Properties)
}

pub(super) struct Declaration {
    pub schema: Schema,
    pub message: bool,
}

pub(super) fn load(dir: &Path, version: Version) -> Result<BTreeMap<String, Declaration>, String> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            paths.push(path);
        }
    }
    if paths.is_empty() {
        return Err(format!("{}: no JSON schemas found", dir.display()));
    }
    paths.sort_unstable();

    let mut declarations = BTreeMap::<String, Declaration>::new();
    for path in paths {
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let doc: Document = serde_json::from_slice(&bytes)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        // A flattened Serde struct buffers arbitrary-precision JSON numbers as maps.
        let root: Schema = serde_json::from_slice(&bytes)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| format!("{}: invalid schema filename", path.display()))?;
        let name = if version == Version::V16 && !name.ends_with("Response") {
            format!("{name}Request")
        } else {
            name.to_owned()
        };
        for (name, schema, message) in doc
            .definitions
            .into_iter()
            .map(|(name, schema)| (name, schema, false))
            .chain(std::iter::once((name, root, true)))
        {
            match declarations.entry(name) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Declaration { schema, message });
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if message || entry.get().message || !entry.get().schema.same_shape(&schema) {
                        return Err(format!(
                            "{}: conflicting declaration of {}",
                            path.display(),
                            entry.key()
                        ));
                    }
                    entry.get_mut().schema.merge_descriptions(schema);
                }
            }
        }
    }
    Ok(declarations)
}

pub(super) fn lift_inline_types(
    declarations: &mut BTreeMap<String, Declaration>,
    compat: &BTreeMap<String, TypeCompat>,
) -> Result<(), String> {
    let mut lifted = BTreeMap::new();
    for (name, declaration) in declarations.iter_mut() {
        lift_properties(&mut declaration.schema, name, compat, &mut lifted)?;
    }
    for (name, rules) in compat {
        if let Some(source) = &rules.copy_schema {
            let schema = lifted
                .get(source)
                .ok_or_else(|| format!("{name}: unknown inline schema {source}"))?
                .schema
                .clone();
            if lifted
                .insert(
                    name.clone(),
                    Declaration {
                        schema,
                        message: false,
                    },
                )
                .is_some()
            {
                return Err(format!("{name}: repeated inline declaration"));
            }
        }
    }
    for (name, declaration) in lifted {
        if declarations.insert(name.clone(), declaration).is_some() {
            return Err(format!(
                "{name}: inline type shadows an existing declaration"
            ));
        }
    }
    Ok(())
}

fn lift_properties(
    schema: &mut Schema,
    parent: &str,
    compat: &BTreeMap<String, TypeCompat>,
    lifted: &mut BTreeMap<String, Declaration>,
) -> Result<(), String> {
    for (wire, property) in &mut schema.properties {
        let name_override = compat.get(parent).and_then(|rules| rules.inline_type(wire));
        let mut field = property;
        while let Some(ref mut items) = field.items {
            field = items;
        }
        if field.variants.is_none() && field.kind.as_deref() != Some("object") {
            if name_override.is_some() {
                return Err(format!(
                    "{parent}.{wire}: expected an inline object or enum"
                ));
            }
            continue;
        }
        let name = name_override
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{parent}{}", wire.to_upper_camel_case()));
        let mut schema = std::mem::take(field);
        field.reference = Some(format!("#/definitions/{name}"));
        lift_properties(&mut schema, &name, compat, lifted)?;
        match lifted.entry(name) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Declaration {
                    schema,
                    message: false,
                });
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                if !entry.get().schema.same_shape(&schema) {
                    return Err(format!(
                        "{parent}.{wire}: conflicting inline schema {}",
                        entry.key()
                    ));
                }
            }
        }
    }
    Ok(())
}
