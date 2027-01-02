use serde_json::Value;

/// Top-level node keys accepted by `fields`, including the structure kept in every tree.
pub const NODE_KEYS: &[&str] = &[
    "absolute",
    "absoluteBounds",
    "annotations",
    "arc",
    "background",
    "blend",
    "board",
    "booleanOperation",
    "boundVariables",
    "brush",
    "characters",
    "childCount",
    "children",
    "clip",
    "codeLinks",
    "componentProperties",
    "componentPropertyDefinitions",
    "constraints",
    "cornerRadius",
    "cornerStyle",
    "cornerSmoothing",
    "dashCap",
    "dashes",
    "description",
    "devChanged",
    "devNote",
    "devResources",
    "devStatus",
    "docsUrl",
    "dynamicStroke",
    "effects",
    "endCap",
    "exports",
    "exposedInstance",
    "features",
    "fills",
    "flows",
    "fontFamily",
    "fontSize",
    "fontStyle",
    "fontWeight",
    "fontVariations",
    "gridCell",
    "grids",
    "guid",
    "hangingList",
    "hangingPunctuation",
    "height",
    "id",
    "innerRadius",
    "interactions",
    "isMask",
    "layout",
    "leadingTrim",
    "letterSpacing",
    "lineDirections",
    "lineHeight",
    "lineIndentations",
    "lineTypes",
    "lineWrapStyles",
    "listSpacing",
    "listStartOffsets",
    "listStyle",
    "locked",
    "mainComponent",
    "mainComponentName",
    "markdown",
    "maskType",
    "maxHeight",
    "maxLines",
    "maxWidth",
    "measurements",
    "minHeight",
    "minWidth",
    "miterAngle",
    "name",
    "opacity",
    "operandOperation",
    "overrides",
    "paragraphIndent",
    "paragraphSpacing",
    "pluginData",
    "pointCount",
    "propertyReferences",
    "repeat",
    "rotation",
    "sectionContentsHidden",
    "segments",
    "showMask",
    "sizing",
    "slot",
    "startCap",
    "strokeAlign",
    "strokeJoin",
    "strokeSides",
    "strokeWeight",
    "strokes",
    "styledRuns",
    "styles",
    "textAlign",
    "textAlignVertical",
    "textAutoResize",
    "textCase",
    "textDecoration",
    "textDecorationColor",
    "textDecorationOffset",
    "textDecorationSkipInk",
    "textDecorationStyle",
    "textDecorationThickness",
    "textDirection",
    "textPath",
    "textPosition",
    "textStyleChanges",
    "textStyleRanges",
    "type",
    "variableModes",
    "vertices",
    "visible",
    "width",
    "widthProfile",
    "wordBreak",
    "wrapStyle",
    "x",
    "y",
];

/// Which layer properties to build. Missing options keep the full, sparse inspection output.
#[derive(Clone, Debug, Default)]
pub struct InspectOptions {
    fields: Option<std::collections::BTreeSet<&'static str>>,
    outline: bool,
}

impl InspectOptions {
    /// Parse the same options for engine commands, control methods and MCP tools.
    pub fn parse(p: &Value) -> Result<Self, String> {
        let outline = match p.get("outline") {
            None => false,
            Some(Value::Bool(v)) => *v,
            Some(_) => return Err("`outline` must be a boolean".into()),
        };
        if outline && p.get("fields").is_some() {
            return Err("`outline: true` cannot be combined with `fields`".into());
        }
        let fields = match p.get("fields") {
            None if outline => Some(["id", "name", "type", "characters", "mainComponentName", "visible"].into_iter().collect()),
            None => None,
            Some(Value::Array(values)) => {
                let mut fields = std::collections::BTreeSet::new();
                for value in values {
                    let key = value.as_str().ok_or("`fields` must be an array of strings")?;
                    let key = NODE_KEYS
                        .iter()
                        .copied()
                        .find(|k| *k == key)
                        .ok_or_else(|| format!("unknown field `{key}`; valid keys: {}", NODE_KEYS.join(", ")))?;
                    fields.insert(key);
                }
                Some(fields)
            }
            Some(_) => return Err("`fields` must be an array of strings".into()),
        };
        Ok(Self { fields, outline })
    }

    /// Whether to abbreviate text in outline mode.
    pub fn outline(&self) -> bool {
        self.outline
    }

    pub fn includes(&self, key: &str) -> bool {
        self.fields.as_ref().is_none_or(|fields| fields.contains(key))
    }

    pub fn explicit(&self, key: &str) -> bool {
        self.fields.as_ref().is_some_and(|fields| fields.contains(key))
    }
}
