//! 3DS:ens två skärmar som matriser: rotationen, PICA:s djupled och skärmrymden.
//!
//! Framebuffertarna är 240x400 och 240x320 och ligger på sidan. Att räkna med 400x240 rakt av
//! ger en bild på högkant.

use ymer_core::Mat4;

/// Vilken skärm en lista ritas till.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Top,
    Bottom,
}

impl Screen {
    pub fn size(self) -> (u32, u32) {
        match self {
            Self::Top => (400, 240),
            Self::Bottom => (320, 240),
        }
    }

    /// Scenens kamera, med skärmens rotation och PICA:s djupled pålagda.
    ///
    /// `RenderList::view_proj` är byggd för en vanlig skärm med
    /// DirectX-djup (z från 0 vid near till w vid far). Rotationen och
    /// djupomläggningen läggs på här i stället för att smyga in i varje
    /// spel.
    pub fn projection(self, view_proj: Mat4) -> Mat4 {
        rotation() * pica_depth() * view_proj
    }

    /// Gränssnittets matris: pixlar in, klippkoordinater ut, roterad.
    pub fn ortho(self) -> Mat4 {
        let (width, height) = self.size();
        // Samma handbyggda matris som motorns skärmrymdspass: x 0..bredd
        // till -1..1, y 0..höjd till 1..-1. Sedan skärmens kvartsvarv.
        //
        // Djupet plattas till en konstant: platta som ritas med en kub har
        // z = ±0.5, och halva kuben hade annars klippts bort. UI_DEPTH
        // ligger strax innanför near, så gränssnittet vinner djuptestet
        // mot scenen och hamnar inte exakt på klippgränsen.
        let pixels = Mat4::from_cols_array_2d(&[
            [2.0 / width as f32, 0.0, 0.0, 0.0],
            [0.0, -2.0 / height as f32, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [-1.0, 1.0, UI_DEPTH, 1.0],
        ]);
        rotation() * pica_depth() * pixels
    }
}

/// Gränssnittets djup i DirectX-led (0 = near). Se [`Screen::ortho`].
const UI_DEPTH: f32 = 1.0e-3;

/// Kvartsvarv som skärmens rotation kräver: tre (270°), samma som citro3d:s `Mtx_OrthoTilt`
/// (se `tests/screen.rs`). Gav rätt bild på en riktig 3DS med demon `ymer-3ds`.
const SCREEN_TURNS: f32 = 3.0;

fn rotation() -> Mat4 {
    Mat4::from_rotation_z(SCREEN_TURNS * core::f32::consts::FRAC_PI_2)
}

/// DirectX-djup till PICA200-djup.
///
/// PICA klipper på -w <= z <= 0, inte 0 <= z <= w. citro3d ställer in
/// `C3D_DepthMap(true, -1.0, 0.0)` (djupvärde = -z/w) och djuptestet
/// `GPU_GREATER`, så near ska hamna på -w (djup 1) och far på 0 (djup 0).
/// Det blir z' = z - w. Utan den här raden ligger hela scenen utanför
/// klippvolymen och ingenting ritas. `clear(.., 0)` i `main` matchar:
/// djup 0 är längst bort.
fn pica_depth() -> Mat4 {
    Mat4::from_cols_array_2d(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, -1.0, 1.0],
    ])
}
