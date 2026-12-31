use alloc::vec::Vec;
use glam::{Vec2, Vec3};

use super::{Vertex, quad, rgb, shade};
use crate::sr1::{forward, right};

const OCTAGON: [Vec2; 8] = [
    Vec2::new(1.0, 0.0),
    Vec2::new(0.7071, 0.7071),
    Vec2::new(0.0, 1.0),
    Vec2::new(-0.7071, 0.7071),
    Vec2::new(-1.0, 0.0),
    Vec2::new(-0.7071, -0.7071),
    Vec2::new(0.0, -1.0),
    Vec2::new(0.7071, -0.7071),
];
const FACE_LIGHT: [f32; 8] = [0.82, 0.96, 1.11, 1.17, 1.04, 0.87, 0.73, 0.71];

struct Model<'a> {
    mesh: &'a mut Vec<Vertex>,
    origin: Vec3,
    right: Vec3,
    back: Vec3,
}

impl<'a> Model<'a> {
    fn new(mesh: &'a mut Vec<Vertex>, origin: Vec3, yaw: f32) -> Self {
        let front = forward(yaw);
        Self {
            mesh,
            origin,
            right: right(front),
            back: -front,
        }
    }

    fn point(&self, p: Vec3) -> Vec3 {
        self.origin + self.right * p.x + Vec3::Y * p.y + self.back * p.z
    }

    fn quad(&mut self, points: [Vec3; 4], color: u32) {
        let points = points.map(|p| self.point(p));
        quad(self.mesh, points, color);
    }

    fn join(&mut self, a: [Vec3; 8], b: [Vec3; 8], color: [u8; 3]) {
        for i in 0..8 {
            let j = (i + 1) % 8;
            self.quad([a[i], a[j], b[j], b[i]], shade(color, FACE_LIGHT[i]));
        }
    }

    fn cap(&mut self, ring: [Vec3; 8], color: u32) {
        for i in 1..7 {
            for point in [ring[0], ring[i], ring[i + 1]] {
                self.mesh.push(Vertex::new(self.point(point), color));
            }
        }
    }
}

fn ring(center: Vec3, width: f32, depth: f32) -> [Vec3; 8] {
    OCTAGON.map(|p| center + Vec3::new(p.x * width, 0.0, p.y * depth))
}

fn limb(model: &mut Model<'_>, joints: [(Vec3, f32); 3], color: [u8; 3]) {
    let rings = joints.map(|(point, girth)| ring(point, girth, girth * 0.9));
    model.join(rings[0], rings[1], color);
    model.join(rings[1], rings[2], color);
}

pub(super) fn person(mesh: &mut Vec<Vertex>, origin: Vec3, yaw: f32, stride: f32, jacket: [u8; 3]) {
    let mut model = Model::new(mesh, origin, yaw);
    let skin = [177, 128, 98];
    let pants = [53, 61, 73];
    let jacket_at = |y, width, depth| ring(Vec3::new(0.0, y, 0.0), width, depth);
    model.join(
        jacket_at(0.82, 0.205, 0.125),
        jacket_at(0.94, 0.22, 0.145),
        jacket,
    );
    model.join(
        jacket_at(0.94, 0.22, 0.145),
        jacket_at(1.31, 0.277, 0.159),
        jacket,
    );
    model.join(
        jacket_at(1.31, 0.277, 0.159),
        jacket_at(1.45, 0.187, 0.12),
        jacket,
    );
    model.cap(jacket_at(1.45, 0.187, 0.12), shade(jacket, 1.02));

    for side in [-1.0, 1.0] {
        let step = side * stride;
        let hip = Vec3::new(side * 0.115, 0.87, 0.0);
        let knee = Vec3::new(
            side * 0.13,
            0.47 + step.max(0.0) * 0.12,
            step * 0.46 - 0.038,
        );
        let ankle = Vec3::new(side * 0.142, 0.115 + step.max(0.0) * 0.30, step);
        limb(
            &mut model,
            [(hip, 0.117), (knee, 0.095), (ankle, 0.076)],
            pants,
        );
        let shoe = ankle + Vec3::new(0.0, -0.05, -0.053);
        let sole = ring(shoe - Vec3::Y * 0.036, 0.092, 0.142);
        let upper = ring(shoe + Vec3::Y * 0.046, 0.083, 0.128);
        model.join(sole, upper, [49, 45, 50]);
        model.cap(upper, rgb([66, 61, 66]));

        let shoulder = Vec3::new(side * 0.253, 1.365, 0.0);
        let elbow = Vec3::new(side * 0.331, 1.085, -step * 0.39);
        let wrist = Vec3::new(side * 0.355, 0.874, -step * 0.73 - 0.045);
        limb(
            &mut model,
            [(shoulder, 0.096), (elbow, 0.076), (wrist, 0.059)],
            jacket,
        );
        let palm = ring(wrist - Vec3::Y * 0.082, 0.046, 0.044);
        model.join(palm, ring(wrist, 0.055, 0.049), skin);
        model.cap(palm, shade(skin, 0.75));
    }

    let neck = Vec3::new(0.0, 1.45, -0.014);
    model.join(
        ring(neck, 0.078, 0.079),
        ring(neck + Vec3::Y * 0.092, 0.087, 0.08),
        skin,
    );
    let jaw = ring(Vec3::new(0.0, 1.51, -0.019), 0.084, 0.09);
    let cheeks = ring(Vec3::new(0.0, 1.63, -0.024), 0.126, 0.115);
    let brow = ring(Vec3::new(0.0, 1.72, -0.014), 0.125, 0.115);
    let crown = ring(Vec3::new(0.0, 1.804, -0.012), 0.084, 0.088);
    model.join(jaw, cheeks, skin);
    model.join(cheeks, brow, skin);
    let hair = [42, 33, 32];
    model.join(brow, crown, hair);
    model.cap(crown, shade(hair, 1.2));
    model.quad([cheeks[1], cheeks[2], brow[2], brow[1]], rgb(hair));
    model.quad([cheeks[2], cheeks[3], brow[3], brow[2]], rgb(hair));
}

fn body_outline(width: f32, nose: f32, tail: f32, y: f32) -> [Vec3; 8] {
    [
        Vec3::new(width, y, nose + 0.32),
        Vec3::new(width, y, tail - 0.32),
        Vec3::new(width * 0.78, y, tail),
        Vec3::new(-width * 0.78, y, tail),
        Vec3::new(-width, y, tail - 0.32),
        Vec3::new(-width, y, nose + 0.32),
        Vec3::new(-width * 0.78, y, nose),
        Vec3::new(width * 0.78, y, nose),
    ]
}

pub(super) fn car(mesh: &mut Vec<Vertex>, origin: Vec3, yaw: f32) {
    let mut model = Model::new(mesh, origin, yaw);
    let paint = [101, 67, 149];
    let side_skirt = body_outline(0.91, -1.78, 1.79, 0.25);
    let belt = body_outline(0.98, -1.92, 1.91, 0.59);
    let deck = body_outline(0.91, -1.83, 1.80, 0.72);
    model.join(side_skirt, belt, [65, 48, 88]);
    model.join(belt, deck, paint);
    model.cap(deck, shade(paint, 1.20));

    let glass_base = [
        Vec3::new(0.78, 0.724, -1.11),
        Vec3::new(0.78, 0.724, 1.15),
        Vec3::new(-0.78, 0.724, 1.15),
        Vec3::new(-0.78, 0.724, -1.11),
    ];
    let roof = [
        Vec3::new(0.55, 1.28, -0.46),
        Vec3::new(0.56, 1.28, 0.56),
        Vec3::new(-0.56, 1.28, 0.56),
        Vec3::new(-0.55, 1.28, -0.46),
    ];
    model.quad(roof, shade(paint, 1.28));
    for i in 0..4 {
        let j = (i + 1) % 4;
        let glass = if i == 1 || i == 3 {
            [91, 124, 128]
        } else {
            [52, 72, 78]
        };
        model.quad([glass_base[i], glass_base[j], roof[j], roof[i]], rgb(glass));
        if i == 0 || i == 2 {
            let a = glass_base[i].lerp(glass_base[j], 0.55);
            let b = glass_base[i].lerp(glass_base[j], 0.59);
            let c = roof[i].lerp(roof[j], 0.59);
            let d = roof[i].lerp(roof[j], 0.55);
            let bias = Vec3::X * if i == 0 { 0.009 } else { -0.009 };
            model.quad([a + bias, b + bias, c + bias, d + bias], rgb([43, 40, 51]));
        }
    }
    for side in [-1.0, 1.0] {
        for z in [-1.22, 1.24] {
            let wheel =
                |x, radius| OCTAGON.map(|p| Vec3::new(x, 0.31 + p.x * radius, z + p.y * radius));
            let tire = wheel(side * 1.013, 0.31);
            model.join(tire, wheel(side * 0.79, 0.31), [34, 33, 35]);
            model.cap(tire, rgb([38, 37, 40]));
            model.cap(wheel(side * 1.020, 0.185), rgb([138, 138, 147]));
            model.cap(wheel(side * 1.025, 0.094), rgb([67, 67, 75]));
        }
        for (z, color) in [(1.917, [228, 87, 83]), (-1.927, [247, 219, 149])] {
            let a = side * 0.47;
            let b = side * 0.74;
            model.quad(
                [
                    Vec3::new(a, 0.48, z),
                    Vec3::new(b, 0.48, z),
                    Vec3::new(b, 0.59, z),
                    Vec3::new(a, 0.59, z),
                ],
                rgb(color),
            );
        }
    }
    model.quad(
        [
            Vec3::new(-0.21, 0.37, 1.86),
            Vec3::new(0.21, 0.37, 1.86),
            Vec3::new(0.21, 0.46, 1.88),
            Vec3::new(-0.21, 0.46, 1.88),
        ],
        rgb([180, 176, 152]),
    );
}
