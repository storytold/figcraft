//! Watch face starter: a 466 x 466 round smartwatch face (active + AOD) for
//! HWHD09-class canvases.
//!
//! The hands sit at 10:08:36 — the time store preview screenshots are expected
//! to show — and the complications carry the standard preview values
//! (7,645 steps, 97 bpm, 80% battery). Layers are named for decomposition into
//! a watchface package later: `bg_*` (background), `time_*` (time), `comp_*`
//! (complications) and `hand_*` (hands).

use serde_json::json;

use super::kit::{H, Kit};
use crate::Result;
use figcraft_doc::NodeId;

const C: f64 = 233.0;

/// A hand of `len` from the centre plus a `tail` behind it, pointing `ang`
/// degrees clockwise from twelve.
fn hand(kit: &mut Kit, parent: NodeId, name: &str, len: f64, tail: f64, wid: f64, ang: f64, color: &str) -> Result<NodeId> {
    let total = len + tail;
    let d = len - total / 2.0;
    let a = ang.to_radians();
    kit.rect(parent, name, [C + d * a.sin() - wid / 2.0, C - d * a.cos() - total / 2.0, wid, total], json!({"fill": color, "rotation": -ang}))
}

/// Centred text of `chars` in text style `style` at (`x`, `y`) in a box of `width`.
fn text_at(kit: &mut Kit, parent: NodeId, name: &str, chars: &str, style: &str, color: &str, x: f64, y: f64, w: f64) -> Result<NodeId> {
    let id = kit.text(parent, chars, style, color)?;
    kit.set(id, json!({"name": name, "x": x, "y": y, "width": w, "textAlign": "center"}))?;
    Ok(id)
}

pub fn build(kit: &mut Kit) -> Result<()> {
    kit.colors(&[
        ("Dial/Background", "#05080F"),
        ("Dial/Accent", "#22D3EE"),
        ("Dial/Text", "#FFFFFF"),
        ("Dial/Muted", "#8E8E93"),
        ("Dial/Track", "#33506B"),
        ("Dial/Index", "#DCE6F0"),
    ])?;
    kit.type_styles(&[("Time/Date", 16.0, "Regular", 22.0), ("Data/Line", 15.0, "Regular", 20.0)])?;

    let page = kit.page()?;

    // Active face: fumé gradient dial, minute track, applied indices, hands at
    // the 10:08:36 preview time and a row of complications.
    let face = kit.frame(page, "Watch face", [0.0, 0.0, 466.0, 466.0], json!({"fill": "Dial/Background", "cornerRadius": 233.0, "clip": true}))?;
    kit.ellipse(face, "bg_outer_ring", [8.0, 8.0, 450.0, 450.0], json!({"fills": [], "stroke": "#1E293B", "strokeWeight": 1.5}))?;
    kit.ellipse(
        face,
        "bg_dial",
        [23.0, 23.0, 420.0, 420.0],
        json!({"fills": [{"type": "radialGradient", "stops": [
            {"position": 0.0, "color": "#16324A"},
            {"position": 0.65, "color": "#0A1A29"},
            {"position": 1.0, "color": "#04070D"},
        ]}], "stroke": "#33506B", "strokeWeight": 1.5}),
    )?;

    for i in 0..60 {
        let a = i as f64 * 6.0;
        let big = i % 5 == 0;
        let (len, wid) = if big { (12.0, 2.5) } else { (7.0, 1.5) };
        let t = a.to_radians();
        kit.rect(
            face,
            &format!("mtick_{i}"),
            [C + 204.0 * t.sin() - wid / 2.0, C - 204.0 * t.cos() - len / 2.0, wid, len],
            json!({"fill": if big { "Dial/Accent" } else { "Dial/Track" }, "rotation": -a}),
        )?;
    }
    for i in 0..12 {
        let a = i as f64 * 30.0;
        let cardinal = i % 3 == 0;
        let (len, wid) = if cardinal { (20.0, 6.0) } else { (14.0, 4.5) };
        let t = a.to_radians();
        kit.rect(
            face,
            &format!("idx_{i}"),
            [C + 178.0 * t.sin() - wid / 2.0, C - 178.0 * t.cos() - len / 2.0, wid, len],
            json!({"fill": if cardinal { "Dial/Accent" } else { "Dial/Index" }, "rotation": -a}),
        )?;
    }

    hand(kit, face, "hand_hour", 133.0, 24.0, 11.0, 304.3, "Dial/Text")?;
    hand(kit, face, "hand_minute", 195.0, 28.0, 7.0, 51.6, "Dial/Text")?;
    hand(kit, face, "hand_second", 200.0, 48.0, 2.5, 216.0, "Dial/Accent")?;
    kit.ellipse(face, "hand_cap", [225.0, 225.0, 16.0, 16.0], json!({"fill": "Dial/Accent"}))?;

    text_at(kit, face, "comp_date", "FRI 18 OCT", "Time/Date", "Dial/Accent", 0.0, 308.0, 466.0)?;

    // Complications row as an auto layout stack, so the template also shows
    // flows: three text runs sharing the dial width.
    let row = kit.stack(face, "comp_stats", H, 24.0, json!(0.0), json!({"mainAlign": "center", "sizingH": "fixed"}))?;
    kit.set(row, json!({"x": 0.0, "y": 348.0, "width": 466.0}))?;
    for (name, chars) in [("comp_steps", "7,645 STEPS"), ("comp_hr", "97 BPM"), ("comp_battery", "80%")] {
        let id = kit.text(row, chars, "Data/Line", "Dial/Muted")?;
        kit.set(id, json!({"name": name}))?;
    }

    // AOD twin: same layout language at a fraction of the brightness — grey
    // hands and cardinal indices only, no second hand, no complications row.
    let aod = kit.frame(page, "Watch face AOD", [506.0, 0.0, 466.0, 466.0], json!({"fill": "#000000", "cornerRadius": 233.0, "clip": true}))?;
    kit.ellipse(aod, "bg_dial_aod", [23.0, 23.0, 420.0, 420.0], json!({"fills": [], "stroke": "#52525B", "strokeWeight": 1.5}))?;
    for i in [0, 3, 6, 9] {
        let a = i as f64 * 30.0;
        let t = a.to_radians();
        kit.rect(
            aod,
            &format!("idx_aod_{i}"),
            [C + 178.0 * t.sin() - 3.0, C - 178.0 * t.cos() - 10.0, 6.0, 20.0],
            json!({"fill": "#52525B", "rotation": -a}),
        )?;
    }
    hand(kit, aod, "hand_hour_aod", 133.0, 24.0, 11.0, 304.3, "#D4D4D8")?;
    hand(kit, aod, "hand_minute_aod", 195.0, 28.0, 7.0, 51.6, "#D4D4D8")?;
    kit.ellipse(aod, "hand_cap_aod", [225.0, 225.0, 16.0, 16.0], json!({"fill": "#71717A"}))?;
    text_at(kit, aod, "comp_date_aod", "18 OCT", "Time/Date", "Dial/Muted", 0.0, 308.0, 466.0)?;

    Ok(())
}
