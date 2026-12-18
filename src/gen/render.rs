use super::{
    schema::{Declaration, Schema},
    Compatibility, Version,
};
use heck::ToSnakeCase;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct TypeCompat {
    module: Option<String>,
    module_doc: Option<Vec<String>>,
    doc: Option<Vec<String>>,
    fields: BTreeMap<String, FieldCompat>,
    variants: BTreeMap<String, String>,
    variant_aliases: BTreeMap<String, String>,
    default: Option<String>,
    derives: Vec<String>,
    display: bool,
    validate: bool,
    pub_use: Option<String>,
    pub(super) copy_schema: Option<String>,
}

impl TypeCompat {
    pub(super) fn inline_type(&self, wire: &str) -> Option<&str> {
        self.fields.get(wire)?.inline_type.as_deref()
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FieldCompat {
    name: Option<String>,
    doc: Option<Vec<String>>,
    inline_type: Option<String>,
    validate: bool,
    identifier_string: bool,
    non_empty: bool,
}

type Imports = BTreeSet<String>;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum IntegerType {
    Unsigned,
    I8,
    U8,
}

impl IntegerType {
    fn rust_name(self, schema: &Schema) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::Unsigned if schema.maximum.is_some_and(|max| max <= f64::from(u8::MAX)) => "u8",
            Self::Unsigned => "u32",
        }
    }

    fn check(self, mut schema: &Schema) -> Result<(), String> {
        while schema.kind.as_deref() == Some("array") {
            schema = schema.items.as_deref().ok_or("array missing items")?;
        }
        if schema.kind.as_deref() != Some("integer") || schema.format.is_some() {
            return Err("integer type rule requires an integer or array of integers".into());
        }
        let (min, max) = match self {
            Self::I8 => (f64::from(i8::MIN), f64::from(i8::MAX)),
            Self::U8 => (0.0, f64::from(u8::MAX)),
            Self::Unsigned => (0.0, f64::from(u32::MAX)),
        };
        if [schema.minimum, schema.maximum]
            .into_iter()
            .flatten()
            .any(|bound| !(min..=max).contains(&bound))
        {
            return Err(format!(
                "schema bounds do not fit {}",
                self.rust_name(schema)
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Module<'a> {
    doc: Option<&'a [String]>,
    imports: Imports,
    body: String,
}

struct Location<'a> {
    group: &'static str,
    module: String,
    declaration: &'a Declaration,
    compat: &'a TypeCompat,
}

const CUSTOM_DATA: &str = "CustomDataType";

pub(super) fn check_compatibility(
    compat: &Compatibility,
    versions: &[&BTreeMap<String, Declaration>],
) -> Result<(), String> {
    for (name, rules) in &compat.types {
        let schemas = || {
            versions
                .iter()
                .filter_map(|declarations| declarations.get(name))
                .map(|declaration| &declaration.schema)
        };
        if schemas().next().is_none() {
            return Err(format!("unknown compatibility type {name}"));
        }
        check_keys(
            rules.fields.keys().map(String::as_str),
            |name| schemas().any(|schema| schema.properties.iter().any(|(key, _)| key == name)),
            "compatibility field",
        )
        .and_then(|()| {
            check_keys(
                rules
                    .variants
                    .keys()
                    .map(String::as_str)
                    .chain(rules.default.as_deref()),
                |name| {
                    schemas()
                        .filter_map(|schema| schema.variants.as_ref())
                        .any(|variants| variants.iter().any(|value| value == name))
                },
                "compatibility variant",
            )
        })
        .map_err(|error| format!("{name}: {error}"))?;
    }
    for (key, integer_type) in &compat.integer_types {
        let (owner, wire) = key
            .split_once('.')
            .map_or((None, key.as_str()), |(owner, wire)| (Some(owner), wire));
        let mut matched = false;
        for (name, declaration) in versions.iter().flat_map(|declarations| declarations.iter()) {
            if owner.is_some_and(|owner| owner != name) {
                continue;
            }
            if let Some((_, property)) = declaration
                .schema
                .properties
                .iter()
                .find(|(field, _)| field == wire)
            {
                matched = true;
                integer_type.check(property).map_err(|error| {
                    format!("integer type rule {key} for {name}.{wire}: {error}")
                })?;
            }
        }
        if !matched {
            return Err(format!("integer type rule {key} matches no schema field"));
        }
    }
    Ok(())
}

pub(super) fn files(
    version: Version,
    declarations: &BTreeMap<String, Declaration>,
    compat: &Compatibility,
) -> Result<BTreeMap<PathBuf, String>, String> {
    let defaults = TypeCompat::default();
    let locations = declarations
        .iter()
        .filter(|(name, _)| version != Version::V201 || name.as_str() != CUSTOM_DATA)
        .map(|(name, declaration)| {
            let compat = compat.types.get(name).unwrap_or(&defaults);
            let (group, stem) = if declaration.message {
                let stem = name
                    .strip_suffix("Request")
                    .or_else(|| name.strip_suffix("Response"))
                    .unwrap_or(name);
                ("messages", stem)
            } else if version == Version::V16 {
                ("types", name.as_str())
            } else if declaration.schema.variants.is_some() {
                ("enumerations", name.as_str())
            } else {
                ("datatypes", name.as_str())
            };
            let module = compat
                .module
                .clone()
                .unwrap_or_else(|| stem.to_snake_case());
            (
                name.as_str(),
                Location {
                    group,
                    module,
                    declaration,
                    compat,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();

    let mut modules = BTreeMap::<_, Module<'_>>::new();
    for (name, location) in &locations {
        let module = modules
            .entry((location.group, &location.module))
            .or_default();
        if let Some(doc) = location.compat.module_doc.as_deref() {
            if module.doc.replace(doc).is_some() {
                return Err(format!(
                    "multiple module_doc overrides for {}",
                    location.module
                ));
            }
        }
        let code = &mut module.body;
        if let Some(reexport) = &location.compat.pub_use {
            writeln!(code, "pub use {reexport};\n").unwrap();
        }
        let result = if location.declaration.schema.variants.is_some() {
            render_enum(code, name, location, version)
        } else {
            render_struct(
                code,
                name,
                location,
                &locations,
                version,
                &mut module.imports,
                &compat.integer_types,
            )
        };
        result.map_err(|error| format!("{name}: {error}"))?;
    }

    let mut files = BTreeMap::new();
    for &group in version.groups() {
        let mut index = String::new();
        for ((_, module), contents) in modules.iter().filter(|((g, _), _)| *g == group) {
            if group == "types" {
                writeln!(index, "mod {module};").unwrap();
            } else {
                writeln!(index, "pub mod {module};").unwrap();
            }
            let mut code = String::new();
            if let Some(doc) = contents.doc {
                write_doc_lines(&mut code, "//!", &doc.join("\n"));
                code.push('\n');
            }
            for import in &contents.imports {
                writeln!(code, "use {import};").unwrap();
            }
            if !contents.imports.is_empty() {
                code.push('\n');
            }
            code.push_str(&contents.body);
            files.insert(PathBuf::from(group).join(format!("{module}.rs")), code);
        }
        if group == "types" {
            index.push('\n');
            for (name, location) in locations
                .iter()
                .filter(|(_, location)| location.group == group)
            {
                writeln!(index, "pub use self::{}::{name};", location.module).unwrap();
            }
        }
        files.insert(PathBuf::from(group).join("mod.rs"), index);
    }
    Ok(files)
}

fn render_enum(
    code: &mut String,
    name: &str,
    location: &Location<'_>,
    version: Version,
) -> Result<(), String> {
    let schema = &location.declaration.schema;
    let compat = location.compat;
    let variants = schema.variants.as_deref().unwrap();
    if schema.kind.as_deref() != Some("string") || variants.is_empty() {
        return Err("expected a nonempty string enum".into());
    }
    check_keys(
        compat.variant_aliases.keys().map(String::as_str),
        |name| variants.iter().any(|value| value == name),
        "compatibility variant",
    )?;
    let default = match &schema.default {
        Some(default) => default.as_str().ok_or("expected a string enum default")?,
        None => compat
            .default
            .as_ref()
            .filter(|default| variants.contains(default))
            .unwrap_or(&variants[0]),
    };
    if !variants.iter().any(|variant| variant == default) {
        return Err(format!("unknown default variant {default}"));
    }

    check_keys(
        compat.variant_aliases.values().map(String::as_str),
        |name| variants.iter().any(|value| value == name),
        "compatibility enum alias",
    )?;
    if version != Version::V21 || compat.doc.is_some() {
        write_doc(code, "", compat.doc.as_deref(), schema);
    }
    derive(code, compat, false);
    writeln!(code, "pub enum {name} {{").unwrap();
    let mut identifiers = BTreeSet::new();
    for value in variants.iter().map(String::as_str) {
        if compat.variant_aliases.values().any(|alias| alias == value) {
            continue;
        }
        let ident = compat
            .variants
            .get(value)
            .cloned()
            .unwrap_or_else(|| variant_name(value));
        if !identifiers.insert(ident.clone()) {
            return Err(format!("duplicate enum identifier for {value}"));
        }
        if value == default {
            writeln!(code, "    #[default]").unwrap();
        }
        if ident != value {
            writeln!(code, "    #[serde(rename = {value:?})]").unwrap();
        }
        if let Some(alias) = compat.variant_aliases.get(value) {
            writeln!(code, "    #[serde(alias = {alias:?})]").unwrap();
        }
        writeln!(code, "    {ident},").unwrap();
    }
    code.push_str("}\n\n");
    render_display(code, name, compat);
    Ok(())
}

fn render_struct(
    code: &mut String,
    name: &str,
    location: &Location<'_>,
    locations: &BTreeMap<&str, Location<'_>>,
    version: Version,
    imports: &mut Imports,
    integer_types: &BTreeMap<String, IntegerType>,
) -> Result<(), String> {
    let schema = &location.declaration.schema;
    let compat = location.compat;
    if schema.kind.as_deref() != Some("object") {
        return Err("expected an object schema".into());
    }
    let properties = || {
        schema
            .properties
            .iter()
            .filter(|(_, field)| {
                version != Version::V201
                    || field.reference.as_deref() != Some("#/definitions/CustomDataType")
            })
            .map(|(name, schema)| (name.as_str(), schema))
    };
    check_keys(
        schema.required.iter().map(String::as_str),
        |name| schema.properties.iter().any(|(key, _)| key == name),
        "required field",
    )?;

    let validated = compat.validate
        || properties()
            .filter_map(|(name, _)| compat.fields.get(name))
            .any(|field| field.validate || field.identifier_string || field.non_empty);
    if validated {
        imports.insert("validator::Validate".into());
    }
    if version != Version::V21 || compat.doc.is_some() {
        write_doc(code, "", compat.doc.as_deref(), schema);
    }
    derive(code, compat, validated);
    code.push_str("#[serde(rename_all = \"camelCase\")]\n");
    writeln!(code, "pub struct {name} {{").unwrap();
    let mut identifiers = BTreeSet::new();
    for (wire, property) in properties() {
        let field = compat.fields.get(wire);
        let ident = field
            .and_then(|field| field.name.clone())
            .unwrap_or_else(|| {
                if wire == "type" {
                    "kind".into()
                } else {
                    wire.to_snake_case()
                }
            });
        if !identifiers.insert(ident.clone()) {
            return Err(format!("duplicate Rust field name {ident}"));
        }
        let integer_type = integer_types
            .get(&format!("{name}.{wire}"))
            .or_else(|| integer_types.get(wire))
            .copied();
        let ty = rust_type(
            property,
            location,
            locations,
            version,
            imports,
            integer_type,
        )
        .map_err(|error| format!("{wire}: {error}"))?;
        let ty = if schema.required.contains(wire) {
            ty
        } else {
            format!("Option<{ty}>")
        };
        let doc = field.and_then(|field| field.doc.as_deref());
        if version != Version::V21 || doc.is_some() {
            write_doc(code, "    ", doc, property);
        }
        if let Some(field) = field {
            let mut rules = Vec::new();
            if (field.identifier_string || field.non_empty)
                && (property.kind.as_deref() != Some("string") || property.format.is_some())
            {
                return Err(format!(
                    "{wire}: identifier_string and non_empty require a plain string"
                ));
            }
            if field.validate || field.non_empty {
                rules.push(
                    validation(property, field.non_empty)
                        .ok_or_else(|| format!("{wire}: no schema bounds to validate"))?,
                );
            }
            if field.identifier_string {
                imports.insert(format!(
                    "crate::{}::helpers::validator::validate_identifier_string",
                    version.name()
                ));
                rules.push("custom(function = \"validate_identifier_string\")".into());
            }
            if !rules.is_empty() {
                writeln!(code, "    #[validate({})]", rules.join(", ")).unwrap();
            }
        }
        if serde_camel_case(&ident) != wire {
            writeln!(code, "    #[serde(rename = {wire:?})]").unwrap();
        }
        render_codec(code, &ty, version, imports);
        writeln!(code, "    pub {ident}: {ty},").unwrap();
    }
    if version == Version::V21 && name == CUSTOM_DATA {
        if schema.additional_properties == Some(false) {
            return Err("custom data schema does not allow additional properties".into());
        }
        code.push_str(
            "    #[serde(flatten)]\n    pub additional_properties: std::collections::BTreeMap<String, serde_json::Value>,\n",
        );
    }
    code.push_str("}\n\n");
    render_display(code, name, compat);
    Ok(())
}

fn write_doc(code: &mut String, indent: &str, override_doc: Option<&[String]>, schema: &Schema) {
    let doc = match (override_doc, &schema.description) {
        (Some(lines), _) => lines.join("\n"),
        (None, Some(description)) => schema_documentation(description),
        (None, None) => return,
    };
    write_doc_lines(code, &format!("{indent}///"), &doc);
}

fn write_doc_lines(code: &mut String, prefix: &str, doc: &str) {
    for line in doc.trim().lines() {
        let line = line.trim_end();
        if line.is_empty() {
            writeln!(code, "{prefix}").unwrap();
        } else {
            writeln!(code, "{prefix} {line}").unwrap();
        }
    }
}

fn schema_documentation(description: &str) -> String {
    let mut lines = description.trim().lines();
    if lines
        .clone()
        .nth(1)
        .is_some_and(|line| line.starts_with("urn:"))
    {
        lines.next();
        lines.next();
    }
    let text = lines
        .map(|line| line.trim().trim_end_matches(" +"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut rest = text.as_str();
    let mut doc = String::new();
    while let Some((before, reference)) = rest.split_once("&lt;&lt;") {
        let Some((reference, after)) = reference.split_once("&gt;&gt;") else {
            break;
        };
        let label = reference
            .split_once(',')
            .map_or(reference, |(_, label)| label);
        if before.ends_with('[') && after.starts_with(']') {
            doc.push_str(before.strip_suffix('[').unwrap());
            rest = after.strip_prefix(']').unwrap();
        } else {
            doc.push_str(before);
            rest = after;
        }
        doc.push_str(label.trim().trim_matches(['[', ']']));
    }
    doc.push_str(rest);
    wrap_schema_doc(&doc.replace('[', "\\[").replace(']', "\\]"))
}

fn wrap_schema_doc(doc: &str) -> String {
    const WIDTH: usize = 85;

    let mut wrapped = String::new();
    for line in doc.lines() {
        let (prefix, text) = if line.starts_with("- ") || line.starts_with("* ") {
            line.split_at(2)
        } else {
            ("", line)
        };
        let continuation = if prefix.is_empty() { "" } else { "  " };
        wrapped.push_str(prefix);
        let mut width = prefix.len();
        let mut first_word = true;
        for word in text.split_whitespace() {
            let word_width = word.chars().count();
            if !first_word {
                if width + 1 + word_width > WIDTH {
                    wrapped.push('\n');
                    wrapped.push_str(continuation);
                    width = continuation.len();
                } else {
                    wrapped.push(' ');
                    width += 1;
                }
            }
            wrapped.push_str(word);
            width += word_width;
            first_word = false;
        }
        wrapped.push('\n');
    }
    wrapped
}

fn rust_type(
    schema: &Schema,
    location: &Location<'_>,
    locations: &BTreeMap<&str, Location<'_>>,
    version: Version,
    imports: &mut Imports,
    integer_type: Option<IntegerType>,
) -> Result<String, String> {
    if let Some(reference) = &schema.reference {
        let name = reference
            .strip_prefix("#/definitions/")
            .ok_or_else(|| format!("unsupported reference {reference}"))?;
        let target = locations
            .get(name)
            .ok_or_else(|| format!("unknown reference {reference}"))?;
        if target.group != location.group || target.module != location.module {
            let version_name = version.name();
            if target.group == "types" {
                imports.insert(format!("crate::{version_name}::types::{name}"));
            } else {
                imports.insert(format!(
                    "crate::{version_name}::{}::{}::{name}",
                    target.group, target.module
                ));
            }
        }
        return Ok(name.into());
    }
    let ty = match (schema.kind.as_deref(), schema.format.as_deref()) {
        (Some("array"), None) => {
            let items = schema.items.as_deref().ok_or("array missing items")?;
            return Ok(format!(
                "Vec<{}>",
                rust_type(items, location, locations, version, imports, integer_type)?
            ));
        }
        (Some("string"), Some("date-time")) => {
            imports.insert("chrono::{DateTime, Utc}".into());
            "DateTime<Utc>"
        }
        (Some("string"), None | Some("uri")) => "String",
        (Some("integer"), None) => integer_type
            .or_else(|| (schema.minimum == Some(0.0)).then_some(IntegerType::Unsigned))
            .map_or("i32", |integer_type| integer_type.rust_name(schema)),
        (Some("number"), None) => {
            imports.insert("rust_decimal::Decimal".into());
            "Decimal"
        }
        (Some("boolean"), None) => "bool",
        (None, None) => "serde_json::Value",
        (kind, format) => {
            return Err(format!(
                "unsupported schema type {kind:?}, format {format:?}"
            ))
        }
    };
    Ok(ty.into())
}

fn render_codec(code: &mut String, ty: &str, version: Version, imports: &mut Imports) {
    if ty == "Option<serde_json::Value>" {
        imports.insert("crate::serde_helpers::deserialize_json_value".into());
        code.push_str(
            "    #[serde(default, deserialize_with = \"deserialize_json_value\", skip_serializing_if = \"Option::is_none\")]\n",
        );
        return;
    }
    let codec = match ty {
        "DateTime<Utc>" | "Option<DateTime<Utc>>" if version != Version::V16 => {
            imports.insert(format!(
                "crate::{}::helpers::datetime_rfc3339",
                version.name()
            ));
            Some(if ty.starts_with("Option<") {
                "datetime_rfc3339::option"
            } else {
                "datetime_rfc3339"
            })
        }
        "Decimal" => Some("rust_decimal::serde::arbitrary_precision"),
        "Option<Decimal>" => Some("rust_decimal::serde::arbitrary_precision_option"),
        _ => None,
    };
    match (codec, ty.starts_with("Option<")) {
        (Some(codec), true) => writeln!(
            code,
            "    #[serde(with = {codec:?}, skip_serializing_if = \"Option::is_none\", default)]"
        )
        .unwrap(),
        (Some(codec), false) => writeln!(code, "    #[serde(with = {codec:?})]").unwrap(),
        (None, true) => code.push_str("    #[serde(skip_serializing_if = \"Option::is_none\")]\n"),
        (None, false) => {}
    }
}

fn validation(schema: &Schema, non_empty: bool) -> Option<String> {
    let (kind, min, max) = match schema.kind.as_deref()? {
        "array" => (
            "length",
            schema.min_items.map(|x| x.to_string()),
            schema.max_items.map(|x| x.to_string()),
        ),
        "string" => (
            "length",
            if non_empty {
                Some(schema.min_length.unwrap_or(0).max(1))
            } else {
                schema.min_length
            }
            .map(|x| x.to_string()),
            schema.max_length.map(|x| x.to_string()),
        ),
        "integer" => (
            "range",
            schema.minimum.map(|x| x.to_string()),
            schema.maximum.map(|x| x.to_string()),
        ),
        _ => return None,
    };
    match (min, max) {
        (Some(min), Some(max)) => Some(format!("{kind}(min = {min}, max = {max})")),
        (Some(min), None) => Some(format!("{kind}(min = {min})")),
        (None, Some(max)) => Some(format!("{kind}(max = {max})")),
        (None, None) => None,
    }
}

fn derive(code: &mut String, compat: &TypeCompat, validated: bool) {
    code.push_str(
        "#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Default",
    );
    if validated {
        code.push_str(", Validate");
    }
    for extra in &compat.derives {
        write!(code, ", {extra}").unwrap();
    }
    code.push_str(")]\n");
}

fn render_display(code: &mut String, name: &str, compat: &TypeCompat) {
    if compat.display {
        writeln!(
            code,
            r#"impl std::fmt::Display for {name} {{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{
        write!(f, "{{:?}}", self)
    }}
}}
"#
        )
        .unwrap();
    }
}

fn variant_name(wire: &str) -> String {
    wire.split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|word| {
            let mut chars = word.chars();
            Some(chars.next()?.to_ascii_uppercase().to_string() + chars.as_str())
        })
        .collect()
}

fn serde_camel_case(ident: &str) -> String {
    let mut words = ident.split('_');
    let mut wire = words.next().unwrap_or_default().to_owned();
    for word in words {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            wire.push(first.to_ascii_uppercase());
            wire.push_str(chars.as_str());
        }
    }
    wire
}

fn check_keys<'a>(
    keys: impl Iterator<Item = &'a str>,
    exists: impl Fn(&str) -> bool,
    kind: &str,
) -> Result<(), String> {
    for key in keys {
        if !exists(key) {
            return Err(format!("unknown {kind} {key}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_type_rules_reject_unknown_fields_and_incompatible_bounds() {
        let declarations = BTreeMap::from([(
            "Example".to_owned(),
            Declaration {
                schema: serde_json::from_str(
                    r#"{"type":"object","properties":{"level":{"type":"array","items":{"type":"integer","maximum":256}}}}"#,
                )
                .unwrap(),
                message: false,
            },
        )]);
        for (key, expected) in [
            ("missing", "matches no schema field"),
            ("Example.level", "schema bounds do not fit u8"),
        ] {
            let compat = Compatibility {
                integer_types: BTreeMap::from([(key.to_owned(), IntegerType::U8)]),
                types: BTreeMap::new(),
            };
            let error = check_compatibility(&compat, &[&declarations]).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn docs_fall_back_to_schema_prose_without_schema_markup() {
        let schema: Schema = serde_json::from_str(
            r#"{"type":"string","description":"Example. Name\r\nurn:x-oca:ocpp:uid:1:42\r\nIdentifies the [&lt;&lt;chargingstation, Charging Station&gt;&gt;]."}"#,
        )
        .unwrap();
        let mut code = String::new();
        write_doc(&mut code, "    ", None, &schema);
        assert_eq!(code, "    /// Identifies the Charging Station.\n");

        code.clear();
        let overlay: FieldCompat =
            serde_json::from_str(r#"{"doc":["See [`Station`].","","Never empty."]}"#).unwrap();
        write_doc(&mut code, "", overlay.doc.as_deref(), &schema);
        assert_eq!(code, "/// See [`Station`].\n///\n/// Never empty.\n");
    }

    #[test]
    fn schema_docs_wrap_prose_and_preserve_list_continuations() {
        let line = format!("{}End of paragraph.", "text ".repeat(17));
        let description = format!("{line}\n\n- {line}");
        let wrapped = schema_documentation(&description);

        assert!(wrapped.lines().all(|line| line.chars().count() <= 85));
        assert!(wrapped.contains("\nEnd of paragraph.\n\n- "));
        assert!(wrapped.contains("\n  text End of paragraph."));
        assert_eq!(
            wrapped.split_whitespace().collect::<Vec<_>>(),
            description.split_whitespace().collect::<Vec<_>>()
        );
    }
}
