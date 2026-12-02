use glam::{Quat, Vec3};

/// The yaw that points a body along the way its hips face, however it lies.
///
/// `rotation` is the hips' rotation relative to their rest pose. The result is a rotation about
/// `Y` alone. It faces the horizontal perpendicular to the rotated `X` axis, which holds the
/// heading whether the body stands, leans or lies on its back or front. When that axis stands
/// near vertical, as on its side, it turns to the rotated `Z` axis, flattened.
pub fn heading_across(rotation: Quat) -> Quat {
    let across = (rotation * Vec3::X).cross(Vec3::Y);
    let on_its_side = (1.0 - across.length() / 0.3).max(0.0).powi(2);
    let ahead = across + (rotation * Vec3::Z).with_y(0.0) * on_its_side;
    if ahead.length_squared() < 1e-8 {
        Quat::IDENTITY
    } else {
        Quat::from_rotation_y(ahead.x.atan2(ahead.z))
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use glam::{Quat, Vec3};

    use super::heading_across;

    struct Lying {
        name: &'static str,
        pelvis: Quat,
    }

    impl Lying {
        fn new(name: &'static str, pelvis: Quat) -> Self {
            Self { name, pelvis }
        }
    }

    #[test]
    fn a_body_heads_the_way_its_hips_point_however_it_lies() {
        let toward = 2.0;
        let turned = Quat::from_rotation_y(toward);
        let cases = [
            Lying::new("upright", turned),
            Lying::new("upright and leaning", turned * Quat::from_rotation_x(0.3)),
            Lying::new("on its back", turned * Quat::from_rotation_x(-FRAC_PI_2)),
            Lying::new(
                "on its back, rocked about its spine",
                turned * Quat::from_rotation_x(-FRAC_PI_2) * Quat::from_rotation_y(0.6),
            ),
            Lying::new(
                "on its front, rocked about its spine",
                turned * Quat::from_rotation_x(FRAC_PI_2) * Quat::from_rotation_y(-0.6),
            ),
            Lying::new("on its side", turned * Quat::from_rotation_z(FRAC_PI_2)),
        ];

        for case in cases {
            let error = (heading_across(case.pelvis) * Vec3::Z).distance(turned * Vec3::Z);
            assert!(error < 1e-4, "{}: heads {error} off", case.name);
        }
    }
}
