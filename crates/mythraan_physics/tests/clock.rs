//! Fixed-step cube regressions across frame schedules.

use std::time::Duration;

use mythraan_app::{App, Time};
use mythraan_math::{glam::Vec3, transform::Transform};
use mythraan_physics::{FallingCube, PhysicsPlugin};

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
