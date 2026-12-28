// Small pictures for the icons the game's systems name for its tools ("Icon=FOLDER_RED", "Icon=.../chemical.png"). The game
// holds the names only; the pictures are drawn here, as shapes on a square of 16 by 16.

use dear_imgui_rs::Ui;

type Color = [f32; 4];
type Points = &'static [[f32; 2]];

/// A picture's parts, drawn in order. Filled outlines are convex.
enum Part {
    Fill(Points, Color),
    /// A line through the points, with its width.
    Line(Points, Color, f32),
    Disc([f32; 2], f32, Color),
    Ring([f32; 2], f32, Color, f32),
}

use Part::*;

const WHITE: Color = [0.88, 0.89, 0.92, 1.0];
const GREY: Color = [0.58, 0.60, 0.65, 1.0];
const DARK: Color = [0.20, 0.21, 0.24, 1.0];
const RED: Color = [0.86, 0.32, 0.30, 1.0];
const ORANGE: Color = [0.93, 0.58, 0.24, 1.0];
const YELLOW: Color = [0.93, 0.79, 0.33, 1.0];
const GREEN: Color = [0.42, 0.74, 0.40, 1.0];
const BLUE: Color = [0.36, 0.60, 0.90, 1.0];
const PURPLE: Color = [0.66, 0.46, 0.86, 1.0];

/// The side of the square the shapes are given on.
const SIDE: f32 = 16.0;

fn folder(c: Color) -> Vec<Part> {
    let back = [c[0] * 0.72, c[1] * 0.72, c[2] * 0.72, 1.0];
    vec![
        Fill(&[[1.5, 2.5], [6.5, 2.5], [8.0, 4.5], [1.5, 4.5]], back),
        Fill(&[[1.5, 4.0], [14.5, 4.0], [14.5, 6.5], [1.5, 6.5]], back),
        Fill(&[[1.5, 6.0], [14.5, 6.0], [14.5, 13.5], [1.5, 13.5]], c),
    ]
}

fn circle(c: Color) -> Vec<Part> {
    vec![Disc([8.0, 8.0], 5.5, c)]
}

/// The picture of the icon `name`: a stock name, or an image file's path, of which the file's name counts.
fn parts(name: &str) -> Option<Vec<Part>> {
    let file = name.rsplit('/').next().unwrap_or(name);
    Some(match file.strip_suffix(".png").unwrap_or(file) {
        "FOLDER_RED" => folder(RED),
        "FOLDER_ORENGE" => folder(ORANGE),
        "FOLDER_YELLOW" => folder(YELLOW),
        "FOLDER_GREEN" => folder(GREEN),
        "FOLDER_BLUE" => folder(BLUE),
        "CIRCLE_RED" => circle(RED),
        "CIRCLE_YELLOW" => circle(YELLOW),
        "CIRCLE_GREEN" => circle(GREEN),
        "CIRCLE_BLUE" => circle(BLUE),
        "CIRCLE_PURPLE" => circle(PURPLE),
        "CIRCLE_BLACK" => vec![Disc([8.0, 8.0], 5.5, DARK), Ring([8.0, 8.0], 5.5, GREY, 1.0)],
        // A film strip.
        "ANIMATION" => vec![
            Fill(&[[1.5, 3.0], [14.5, 3.0], [14.5, 13.0], [1.5, 13.0]], GREY),
            Fill(&[[4.5, 4.5], [11.5, 4.5], [11.5, 11.5], [4.5, 11.5]], DARK),
            Fill(&[[6.5, 5.5], [10.5, 8.0], [6.5, 10.5]], WHITE),
            Line(&[[3.0, 4.0], [3.0, 12.0]], DARK, 1.0),
            Line(&[[13.0, 4.0], [13.0, 12.0]], DARK, 1.0),
        ],
        // A cog.
        "SYSTEM" => vec![
            Line(&[[8.0, 1.5], [8.0, 14.5]], GREY, 2.5),
            Line(&[[1.5, 8.0], [14.5, 8.0]], GREY, 2.5),
            Line(&[[3.4, 3.4], [12.6, 12.6]], GREY, 2.5),
            Line(&[[12.6, 3.4], [3.4, 12.6]], GREY, 2.5),
            Disc([8.0, 8.0], 4.6, GREY),
            Disc([8.0, 8.0], 2.0, DARK),
        ],
        // A loudspeaker.
        "SOUND" => vec![
            Fill(&[[1.5, 6.0], [4.5, 6.0], [4.5, 10.0], [1.5, 10.0]], BLUE),
            Fill(&[[4.5, 6.0], [8.5, 2.5], [8.5, 13.5], [4.5, 10.0]], BLUE),
            Line(&[[10.5, 5.5], [11.5, 8.0], [10.5, 10.5]], WHITE, 1.2),
            Line(&[[12.7, 3.8], [14.3, 8.0], [12.7, 12.2]], WHITE, 1.2),
        ],
        // Hills under a sun.
        "SCENE" => vec![
            Disc([11.5, 4.5], 2.0, YELLOW),
            Fill(&[[1.0, 13.5], [6.0, 5.0], [11.0, 13.5]], GREEN),
            Fill(&[[7.0, 13.5], [11.0, 8.5], [15.0, 13.5]], [0.30, 0.58, 0.32, 1.0]),
        ],
        // A cube.
        "MODEL" => vec![
            Fill(&[[8.0, 1.5], [14.0, 4.7], [8.0, 8.0], [2.0, 4.7]], [0.62, 0.78, 0.96, 1.0]),
            Fill(&[[2.0, 4.7], [8.0, 8.0], [8.0, 14.5], [2.0, 11.3]], BLUE),
            Fill(&[[8.0, 8.0], [14.0, 4.7], [14.0, 11.3], [8.0, 14.5]], [0.24, 0.42, 0.68, 1.0]),
        ],
        // A burst.
        "EFFECT" => vec![
            Fill(&[[8.0, 1.0], [9.8, 8.0], [8.0, 15.0], [6.2, 8.0]], YELLOW),
            Fill(&[[1.0, 8.0], [8.0, 6.2], [15.0, 8.0], [8.0, 9.8]], YELLOW),
            Line(&[[4.0, 4.0], [12.0, 12.0]], ORANGE, 1.2),
            Line(&[[12.0, 4.0], [4.0, 12.0]], ORANGE, 1.2),
            Disc([8.0, 8.0], 2.0, WHITE),
        ],
        "CONTROLLER" => vec![
            Disc([4.5, 9.0], 3.5, GREY),
            Disc([11.5, 9.0], 3.5, GREY),
            Fill(&[[4.5, 5.5], [11.5, 5.5], [11.5, 10.5], [4.5, 10.5]], GREY),
            Line(&[[4.5, 6.8], [4.5, 10.2]], DARK, 1.2),
            Line(&[[2.8, 8.5], [6.2, 8.5]], DARK, 1.2),
            Disc([11.5, 7.2], 0.9, RED),
            Disc([11.5, 10.2], 0.9, GREEN),
        ],
        "SCREEN" => vec![
            Fill(&[[1.5, 3.0], [14.5, 3.0], [14.5, 11.5], [1.5, 11.5]], GREY),
            Fill(&[[2.8, 4.3], [13.2, 4.3], [13.2, 10.2], [2.8, 10.2]], BLUE),
            Fill(&[[5.5, 13.0], [10.5, 13.0], [10.5, 14.2], [5.5, 14.2]], GREY),
            Line(&[[8.0, 11.5], [8.0, 13.5]], GREY, 1.6),
        ],
        "PLAYER" => vec![
            Disc([8.0, 4.8], 2.8, WHITE),
            Fill(&[[5.5, 8.5], [10.5, 8.5], [13.0, 14.0], [3.0, 14.0]], GREEN),
        ],
        "PALETTE_ICON_4" => vec![
            Disc([8.0, 8.0], 6.0, WHITE),
            Disc([5.2, 6.2], 1.3, RED),
            Disc([8.4, 4.4], 1.3, YELLOW),
            Disc([11.2, 6.6], 1.3, GREEN),
            Disc([5.4, 9.8], 1.3, BLUE),
            Disc([10.0, 10.6], 1.7, DARK),
        ],
        "LAYOUT" => vec![
            Fill(&[[1.5, 2.5], [14.5, 2.5], [14.5, 5.0], [1.5, 5.0]], BLUE),
            Fill(&[[1.5, 6.0], [5.5, 6.0], [5.5, 13.5], [1.5, 13.5]], GREY),
            Fill(&[[6.5, 6.0], [14.5, 6.0], [14.5, 13.5], [6.5, 13.5]], WHITE),
        ],
        // A window with controls.
        "UI" => vec![
            Fill(&[[1.5, 2.5], [14.5, 2.5], [14.5, 13.5], [1.5, 13.5]], GREY),
            Fill(&[[2.5, 5.5], [13.5, 5.5], [13.5, 12.5], [2.5, 12.5]], DARK),
            Fill(&[[4.0, 7.0], [12.0, 7.0], [12.0, 8.4], [4.0, 8.4]], BLUE),
            Fill(&[[4.0, 9.8], [9.0, 9.8], [9.0, 11.2], [4.0, 11.2]], WHITE),
        ],
        "Camera" => vec![
            Fill(&[[1.5, 5.0], [10.0, 5.0], [10.0, 12.0], [1.5, 12.0]], GREY),
            Fill(&[[10.5, 8.0], [14.5, 5.0], [14.5, 12.0], [10.5, 9.0]], GREY),
            Disc([5.75, 8.5], 2.2, BLUE),
        ],
        // A flask.
        "chemical" => vec![
            Fill(&[[6.3, 2.0], [9.7, 2.0], [9.7, 7.0], [6.3, 7.0]], WHITE),
            Fill(&[[6.3, 6.5], [9.7, 6.5], [13.5, 13.0], [12.5, 14.5], [3.5, 14.5], [2.5, 13.0]], WHITE),
            Fill(&[[5.3, 10.0], [10.7, 10.0], [12.3, 12.9], [11.8, 13.5], [4.2, 13.5], [3.7, 12.9]], GREEN),
            Line(&[[5.2, 2.0], [10.8, 2.0]], WHITE, 1.4),
        ],
        // Two pieces joined.
        "CombineIntegration" => vec![
            Fill(&[[1.5, 6.5], [8.0, 6.5], [8.0, 13.5], [1.5, 13.5]], GREEN),
            Fill(&[[8.0, 2.5], [14.5, 2.5], [14.5, 9.5], [8.0, 9.5]], BLUE),
            Disc([8.0, 8.0], 2.2, YELLOW),
        ],
        // A bolt.
        "SpecialPower" => vec![
            Fill(&[[9.5, 1.0], [3.5, 9.0], [8.0, 9.0]], YELLOW),
            Fill(&[[6.5, 15.0], [12.5, 7.0], [8.0, 7.0]], YELLOW),
        ],
        // Scales.
        "GameBalanceClientParam" => vec![
            Line(&[[8.0, 2.0], [8.0, 13.5]], GREY, 1.4),
            Line(&[[2.5, 4.5], [13.5, 4.5]], GREY, 1.4),
            Line(&[[5.0, 13.8], [11.0, 13.8]], GREY, 1.6),
            Fill(&[[1.0, 9.0], [6.0, 9.0], [4.8, 11.0], [2.2, 11.0]], YELLOW),
            Fill(&[[10.0, 9.0], [15.0, 9.0], [13.8, 11.0], [11.2, 11.0]], YELLOW),
            Line(&[[1.3, 9.0], [3.5, 4.5], [5.7, 9.0]], GREY, 0.8),
            Line(&[[10.3, 9.0], [12.5, 4.5], [14.7, 9.0]], GREY, 0.8),
        ],
        "NavMeshIcon" => vec![
            Fill(&[[1.5, 12.0], [6.0, 3.5], [8.5, 11.0]], GREEN),
            Fill(&[[6.0, 3.5], [14.0, 5.0], [8.5, 11.0]], [0.30, 0.58, 0.32, 1.0]),
            Line(&[[1.5, 12.0], [6.0, 3.5], [14.0, 5.0], [8.5, 11.0], [1.5, 12.0]], WHITE, 0.9),
            Line(&[[6.0, 3.5], [8.5, 11.0], [14.0, 13.5], [14.0, 5.0]], WHITE, 0.9),
        ],
        // An eye.
        "Perception" => vec![
            Fill(&[[1.0, 8.0], [4.5, 4.6], [8.0, 3.6], [11.5, 4.6], [15.0, 8.0], [11.5, 11.4], [8.0, 12.4], [4.5, 11.4]], WHITE),
            Disc([8.0, 8.0], 3.0, BLUE),
            Disc([8.0, 8.0], 1.3, DARK),
        ],
        "BLACKBOARD" => vec![
            Fill(&[[1.0, 2.5], [15.0, 2.5], [15.0, 13.0], [1.0, 13.0]], ORANGE),
            Fill(&[[2.2, 3.7], [13.8, 3.7], [13.8, 11.8], [2.2, 11.8]], [0.16, 0.34, 0.26, 1.0]),
            Line(&[[4.0, 6.0], [10.0, 6.0]], WHITE, 1.0),
            Line(&[[4.0, 8.6], [12.0, 8.6]], WHITE, 1.0),
        ],
        // Steps joined by lines.
        "EventSettingParam" => vec![
            Line(&[[4.0, 4.0], [12.0, 4.0]], GREY, 1.2),
            Line(&[[4.0, 4.0], [4.0, 12.0], [12.0, 12.0]], GREY, 1.2),
            Disc([4.0, 4.0], 2.4, YELLOW),
            Disc([12.0, 4.0], 2.0, BLUE),
            Disc([12.0, 12.0], 2.0, RED),
        ],
        "GRASS" => vec![
            Fill(&[[4.5, 14.0], [1.5, 5.0], [7.0, 14.0]], GREEN),
            Fill(&[[6.5, 14.0], [8.0, 2.0], [9.5, 14.0]], GREEN),
            Fill(&[[9.0, 14.0], [14.5, 5.0], [11.5, 14.0]], GREEN),
        ],
        // A flag.
        "Challenge" => vec![
            Fill(&[[4.5, 2.5], [13.5, 5.5], [4.5, 8.5]], RED),
            Line(&[[4.0, 1.5], [4.0, 14.5]], WHITE, 1.4),
        ],
        // A disk.
        "GameData" => vec![
            Fill(&[[2.0, 2.0], [12.0, 2.0], [14.0, 4.0], [14.0, 14.0], [2.0, 14.0]], BLUE),
            Fill(&[[4.5, 2.0], [10.5, 2.0], [10.5, 6.0], [4.5, 6.0]], WHITE),
            Fill(&[[4.0, 8.5], [12.0, 8.5], [12.0, 14.0], [4.0, 14.0]], WHITE),
            Line(&[[9.0, 2.8], [9.0, 5.2]], DARK, 1.2),
        ],
        "PerimeterAnalyserParam" => vec![
            Ring([8.0, 8.0], 6.2, GREY, 1.0),
            Ring([8.0, 8.0], 3.8, GREEN, 1.2),
            Disc([8.0, 8.0], 1.5, WHITE),
        ],
        // A magnifying glass.
        "spy" => vec![Line(&[[9.8, 9.8], [14.0, 14.0]], GREY, 2.4), Disc([6.5, 6.5], 4.2, BLUE), Ring([6.5, 6.5], 4.6, WHITE, 1.4)],
        // A blank page.
        "DEFAULT" => vec![
            Fill(&[[3.0, 1.5], [9.5, 1.5], [13.0, 5.0], [13.0, 14.5], [3.0, 14.5]], WHITE),
            Fill(&[[9.5, 1.5], [13.0, 5.0], [9.5, 5.0]], GREY),
        ],
        _ => return None,
    })
}

/// Draws the picture of the icon `name` at the start of a line. False, with nothing drawn, for a name without one.
pub(super) fn draw(ui: &Ui, name: &str) -> bool {
    let Some(parts) = parts(name) else { return false };
    let (at, side) = (ui.cursor_screen_pos(), ui.text_line_height());
    let scale = side / SIDE;
    let to = |p: &[f32; 2]| [at[0] + p[0] * scale, at[1] + p[1] * scale];
    let list = ui.get_window_draw_list();
    for part in parts {
        match part {
            Fill(points, c) => list.add_polyline(points.iter().map(to).collect::<Vec<_>>(), c).filled(true).build(),
            Line(points, c, w) => list.add_polyline(points.iter().map(to).collect::<Vec<_>>(), c).thickness(w * scale).build(),
            Disc(p, r, c) => list.add_circle(to(&p), r * scale, c).filled(true).build(),
            Ring(p, r, c, w) => list.add_circle(to(&p), r * scale, c).thickness(w * scale).build(),
        }
    }
    ui.dummy([side, side]);
    ui.same_line();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_counts_by_its_file() {
        assert!(parts("%PROJECT_SETTING%/ResourceIcon/Challenge.png").is_some());
        assert!(parts("FOLDER_RED").is_some());
        assert!(parts("").is_none());
    }
}
