//! Human-readable dumps of a generated sector for `trenchgen` (P4-02 subset
//! of P4-08): a text summary and an SVG of the macro graph.

use std::fmt::Write as _;

use crate::config::BandConfig;
use crate::graph::PassageKind;
use crate::output::GeneratedSector;

/// A text summary: chambers, passages, thermoclines and graph metrics.
pub fn summary(sector: &GeneratedSector) -> String {
    let g = &sector.graph;
    let m = &sector.metrics.graph;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "sector {} of campaign {}: {} chambers, {} tunnels, {} chimneys, {} loops, {} bridges, {} components",
        sector.sector,
        sector.campaign.0,
        m.chambers,
        m.tunnels,
        m.chimneys,
        m.loops,
        m.bridges,
        m.components
    );
    let _ = writeln!(
        s,
        "  passages {:.0} m in total, narrowest {:.1} m across",
        m.passage_length_m, m.min_clearance_m
    );
    for t in &sector.thermoclines {
        let across: Vec<String> = g
            .chimneys_across(t.depth_m)
            .map(|p| format!("{}-{}", p.from, p.to))
            .collect();
        let _ = writeln!(
            s,
            "  thermocline {:.1} m (loss {:.2}), chimneys across: {}",
            t.depth_m,
            t.energy_loss,
            across.join(" ")
        );
    }
    for (i, c) in g.chambers.iter().enumerate() {
        let _ = writeln!(
            s,
            "  chamber {i}{}: ({:.0}, {:.0}) {:.0} m, r {:.0}, open {:.0}-{:.0} m, {} passages",
            if i == g.entry { " (entry)" } else { "" },
            c.centre.x,
            c.centre.y,
            c.centre.z,
            c.radius_m,
            c.top_m(),
            c.bottom_m(),
            g.degree(i)
        );
    }
    for p in &g.passages {
        let _ = writeln!(
            s,
            "  {:?} {}-{}: {:.0} m long, drops {:.0} m over {:.0} m, {:.1} m across",
            p.kind,
            p.from,
            p.to,
            p.length_m(),
            p.drop_m(),
            p.run_m(),
            p.clearance_m()
        );
    }
    s
}

/// Plan view scale, pixels per metre.
const PLAN_PX_PER_M: f32 = 0.75;
/// Side view vertical scale, pixels per metre (exaggerated 2x).
const SIDE_PX_PER_M: f32 = 1.5;
const PAD: f32 = 20.0;

/// An SVG with the plan view (x east, y north up) above a side view (x east,
/// depth down, exaggerated 2x). Chambers are circles/ellipses, the entry
/// green; tunnels grey, chimneys orange, drawn as wide as they are open;
/// thermoclines dashed blue.
pub fn graph_svg(sector: &GeneratedSector, band: &BandConfig) -> String {
    let g = &sector.graph;
    let w = band.width_m() * PLAN_PX_PER_M;
    let plan_h = band.height_m() * PLAN_PX_PER_M;
    let side_h = (band.bottom_m() - band.top_m) * SIDE_PX_PER_M;
    let side_top = PAD + plan_h + PAD;
    let px = |x: f32| PAD + x * PLAN_PX_PER_M;
    let py = |y: f32| PAD + plan_h - y * PLAN_PX_PER_M;
    let pz = |z: f32| side_top + (z - band.top_m) * SIDE_PX_PER_M;
    let colour = |k: PassageKind| match k {
        PassageKind::Tunnel => "#888888",
        PassageKind::Chimney => "#e08020",
    };

    let mut s = String::new();
    let _ = writeln!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.0}" height="{:.0}" font-family="monospace" font-size="11">"#,
        w + 2.0 * PAD,
        side_top + side_h + PAD
    );
    let _ = writeln!(s, r##"<rect width="100%" height="100%" fill="#101418"/>"##);
    for (top, h) in [(PAD, plan_h), (side_top, side_h)] {
        let _ = writeln!(
            s,
            r##"<rect x="{PAD}" y="{top:.1}" width="{w:.1}" height="{h:.1}" fill="#2a2a2a" stroke="#555"/>"##
        );
    }
    for t in &sector.thermoclines {
        let y = pz(t.depth_m);
        let _ = writeln!(
            s,
            r##"<line x1="{PAD}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="#4080ff" stroke-dasharray="6 4"/>"##,
            PAD + w
        );
    }
    // Passages under chambers, both views.
    for p in &g.passages {
        let width = p.clearance_m() * PLAN_PX_PER_M;
        let c = colour(p.kind);
        let _ = writeln!(
            s,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{c}" stroke-width="{width:.1}" stroke-linecap="round" opacity="0.8"/>"#,
            px(p.a.x),
            py(p.a.y),
            px(p.b.x),
            py(p.b.y)
        );
        let _ = writeln!(
            s,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{c}" stroke-width="{width:.1}" stroke-linecap="round" opacity="0.8"/>"#,
            px(p.a.x),
            pz(p.a.z),
            px(p.b.x),
            pz(p.b.z)
        );
    }
    for (i, c) in g.chambers.iter().enumerate() {
        let fill = if i == g.entry { "#30a050" } else { "#3a5a70" };
        let _ = writeln!(
            s,
            r##"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{fill}" fill-opacity="0.7" stroke="#cde"/>"##,
            px(c.centre.x),
            py(c.centre.y),
            c.radius_m * PLAN_PX_PER_M
        );
        let _ = writeln!(
            s,
            r##"<ellipse cx="{:.1}" cy="{:.1}" rx="{:.1}" ry="{:.1}" fill="{fill}" fill-opacity="0.7" stroke="#cde"/>"##,
            px(c.centre.x),
            pz(c.centre.z),
            c.radius_m * PLAN_PX_PER_M,
            c.half_height_m * SIDE_PX_PER_M
        );
        for y in [py(c.centre.y), pz(c.centre.z)] {
            let _ = writeln!(
                s,
                r##"<text x="{:.1}" y="{:.1}" fill="#fff" text-anchor="middle" dominant-baseline="middle">{i}</text>"##,
                px(c.centre.x),
                y
            );
        }
    }
    let _ = writeln!(
        s,
        r##"<text x="{PAD}" y="{:.1}" fill="#ccc">seed {} sector {}: plan (top), side x/depth (bottom, depth x2)</text>"##,
        PAD - 6.0,
        sector.campaign.0,
        sector.sector
    );
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GenConfig, generate};
    use pinger_core::Seed;

    #[test]
    fn dumps_mention_every_chamber_and_passage() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(3), 0, &cfg).expect("generate");
        let svg = graph_svg(&sector, &cfg.band);
        let n = sector.graph.chambers.len();
        assert!(svg.starts_with("<svg"));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert_eq!(svg.matches("<circle").count(), n);
        assert_eq!(svg.matches("<ellipse").count(), n);
        assert_eq!(
            svg.matches("<line").count(),
            2 * sector.graph.passages.len() + sector.thermoclines.len()
        );
        let text = summary(&sector);
        assert_eq!(text.matches("  chamber ").count(), n);
        assert!(text.contains("(entry)"));
    }
}
