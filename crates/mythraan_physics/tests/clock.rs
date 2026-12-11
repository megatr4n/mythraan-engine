//! Fixed-step physics regressions across frame schedules.

use std::time::Duration;

use mythraan_app::{App, Time};
use mythraan_math::{
    glam::{Quat, Vec3},
    transform::Transform,
};
use mythraan_physics::{BoxMotion, FallingBox, FallingBoxes, FallingCube, PhysicsPlugin};

fn app() -> App {
    let cube = FallingCube::new(Transform {
        translation: Vec3::Y * 2.0,
        ..Transform::IDENTITY
    })
    .unwrap();
    let mut app = App::new();
    app.insert_resource(cube).add_plugin(PhysicsPlugin);
    app
}

fn sample(app: &App) -> (u64, Transform) {
    let resources = app.world().resources();
    let ticks = resources.get::<Time>().unwrap().fixed_ticks();
    let pose = resources.get::<FallingCube>().unwrap().pose(1.0).unwrap();
    (ticks, pose)
}

#[test]
fn fixed_simulation_matches_at_30_60_and_144_hz() {
    let endpoints = [30, 60, 144].map(|rate| {
        let mut app = app();
        let mut elapsed = 0;
        for frame in 1..=rate * 3 {
            let next = frame * 1_000_000_000 / rate;
            app.update(Duration::from_nanos(next - elapsed)).unwrap();
            elapsed = next;
            if frame == rate / 3 {
                let (_, pose) = sample(&app);
                assert!((0.5..1.6).contains(&pose.translation.y));
            }
        }
        sample(&app)
    });
    let (ticks, pose) = endpoints[0];
    assert_eq!(ticks, 180);
    assert!((pose.translation.y - 0.5).abs() <= 0.01);
    assert!(endpoints.iter().all(|&sample| sample == (ticks, pose)));
}

#[test]
fn long_frames_drop_excess_time_instead_of_accumulating_physics_debt() {
    let mut capped = app();
    capped.set_max_substeps(2);
    capped.update(Duration::from_secs(5)).unwrap();
    assert_eq!(sample(&capped).0, 2);

    let mut reference = app();
    reference.run_headless(2, Time::FIXED_STEP).unwrap();
    assert_eq!(sample(&capped), sample(&reference));
    capped.update(Duration::ZERO).unwrap();
    assert_eq!(sample(&capped), sample(&reference));
}

fn scheduled_box_pose(start: Transform, rate: u64) -> Transform {
    let mut app = App::new();
    app.insert_resource(FallingBox::new(start).unwrap())
        .add_plugin(PhysicsPlugin);
    let mut elapsed = 0;
    for frame in 1..=4 * rate {
        let next = frame * 1_000_000_000 / rate;
        app.update(Duration::from_nanos(next - elapsed)).unwrap();
        elapsed = next;
    }
    let resources = app.world().resources();
    assert_eq!(resources.get::<Time>().unwrap().fixed_ticks(), 240);
    let pose = resources.get::<FallingBox>().unwrap().pose(1.0).unwrap();
    assert!(pose.translation.y < start.translation.y - 1.0);
    assert_eq!(pose.scale, start.scale);
    pose
}

#[test]
fn fixed_box_simulation_matches_at_30_60_and_144_hz() {
    let props = [
        (Vec3::ONE, Quat::from_rotation_x(0.38)),
        (
            Vec3::new(1.8, 1.4, 0.3),
            Quat::from_rotation_z(0.35) * Quat::from_rotation_x(0.28),
        ),
        (Vec3::new(0.55, 2.1, 0.55), Quat::from_rotation_z(0.48)),
    ];
    for (scale, rotation) in props {
        let start = Transform {
            translation: Vec3::Y * 2.5,
            rotation,
            scale,
        };
        let endpoints = [30, 60, 144].map(|rate| scheduled_box_pose(start, rate));
        assert_eq!(endpoints, [endpoints[0]; 3]);
    }
}

#[test]
fn colliding_group_matches_at_30_60_and_144_hz() {
    let starts = [0.5, 2.5].map(|height| Transform {
        translation: Vec3::Y * height,
        ..Transform::IDENTITY
    });
    let endpoints = [30, 60, 144].map(|rate| {
        let mut app = App::new();
        app.insert_resource(FallingBoxes::new(&starts).unwrap())
            .add_plugin(PhysicsPlugin);
        let mut elapsed = 0;
        for frame in 1..=4 * rate {
            let next = frame * 1_000_000_000 / rate;
            app.update(Duration::from_nanos(next - elapsed)).unwrap();
            elapsed = next;
        }
        let resources = app.world().resources();
        assert_eq!(resources.get::<Time>().unwrap().fixed_ticks(), 240);
        let group = resources.get::<FallingBoxes>().unwrap();
        [0, 1].map(|index| group.pose(index, 1.0).unwrap())
    });
    assert!((endpoints[0][1].translation.y - 1.5).abs() < 0.01);
    assert_eq!(endpoints, [endpoints[0]; 3]);
}

#[test]
fn fixed_platform_contact_replays_across_frame_schedules() {
    let platform = Transform {
        translation: Vec3::Y,
        scale: Vec3::new(2.6, 0.2, 2.0),
        ..Transform::IDENTITY
    };
    let cube = Transform {
        translation: Vec3::Y * 2.7,
        ..Transform::IDENTITY
    };
    let run = |rate: u64, use_platform| {
        let mut app = App::new();
        let preview = if use_platform {
            FallingBoxes::with_bodies(&[(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)])
                .unwrap()
        } else {
            FallingBoxes::new(&[cube]).unwrap()
        };
        app.insert_resource(preview).add_plugin(PhysicsPlugin);
        let mut elapsed = 0;
        for frame in 1..=4 * rate {
            let next = frame * 1_000_000_000 / rate;
            app.update(Duration::from_nanos(next - elapsed)).unwrap();
            elapsed = next;
        }
        let resources = app.world().resources();
        assert_eq!(resources.get::<Time>().unwrap().fixed_ticks(), 240);
        resources
            .get::<FallingBoxes>()
            .unwrap()
            .pose(0, 1.0)
            .unwrap()
    };
    let endpoints = [30, 60, 144].map(|rate| run(rate, true));
    assert_eq!(endpoints, [endpoints[0]; 3]);
    assert!((endpoints[0].translation.y - 1.6).abs() < 0.01);
    assert!((run(60, false).translation.y - 0.5).abs() < 0.01);
}

#[test]
fn lift_and_rider_match_across_frame_schedules() {
    let platform = Transform {
        translation: Vec3::Y,
        scale: Vec3::new(2.6, 0.2, 2.0),
        ..Transform::IDENTITY
    };
    let cube = Transform {
        translation: Vec3::Y * 2.7,
        ..Transform::IDENTITY
    };
    let endpoints = [30, 60, 144].map(|rate: u64| {
        let mut app = App::new();
        let preview = FallingBoxes::with_lift(
            &[(cube, BoxMotion::Dynamic), (platform, BoxMotion::Static)],
            1,
        )
        .unwrap();
        app.insert_resource(preview).add_plugin(PhysicsPlugin);
        let mut elapsed = 0;
        for frame in 1..=5 * rate {
            let next = frame * 1_000_000_000 / rate;
            app.update(Duration::from_nanos(next - elapsed)).unwrap();
            elapsed = next;
        }
        let resources = app.world().resources();
        assert_eq!(resources.get::<Time>().unwrap().fixed_ticks(), 300);
        let preview = resources.get::<FallingBoxes>().unwrap();
        [0, 1].map(|index| preview.pose(index, 1.0).unwrap())
    });
    assert_eq!(endpoints, [endpoints[0]; 3]);
    let [rider, lift] = endpoints[0];
    assert_eq!(lift.translation.y, 2.0);
    assert!((rider.translation.y - 2.6).abs() < 0.01);
}
