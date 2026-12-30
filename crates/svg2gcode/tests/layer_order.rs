use plotte_rs_svg2gcode::load_svg_str;

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
<path d="M 1 1 L 2 2" fill="none" stroke="#ff0000"/>
<path d="M 3 3 L 4 4" fill="none" stroke="#ff0000"/>
<path d="M 5 5 L 6 6" fill="none" stroke="#00ff00"/>
<path d="M 7 7 L 8 8" fill="none" stroke="#0000ff"/>
</svg>"##;

#[test]
fn color_layers_use_descending_count_then_color_order() {
    for _ in 0..20 {
        let artwork = load_svg_str(SVG, 0.05, "layer-order".into()).expect("load SVG");
        let layers = artwork
            .layers
            .iter()
            .map(|layer| (layer.color.as_str(), layer.polylines.len()))
            .collect::<Vec<_>>();

        assert_eq!(layers, [("#ff0000", 2), ("#0000ff", 1), ("#00ff00", 1)]);
    }
}
