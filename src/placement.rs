use bevy::math::{DMat4, DVec3};
use bevy_3d_tiles::geodesy::{WGS84_ECC_SQ, WGS84_EQUATORIAL_RADIUS_M, geodetic_to_ecef};
use serde_json::Value;

#[derive(Clone, Copy, Debug)]
pub struct Sphere {
    pub center: DVec3,
    pub radius: f64,
}

pub struct Geodetic {
    pub latitude: f64,
    pub longitude: f64,
    pub height: f64,
}

pub fn without_query(url: &str) -> &str {
    url.split('?').next().unwrap_or(url)
}

pub fn fetch(url: &str) -> Result<String, String> {
    reqwest::blocking::get(url)
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.text())
        // reqwest errors print the url, which has the key of the model
        .map_err(|error| format!("{}: {}", without_query(url), error.without_url()))
}

pub fn model_sphere(url: &str) -> Result<Sphere, String> {
    let tileset: Value = serde_json::from_str(&fetch(url)?)
        .map_err(|error| format!("{} is not a tileset: {error}", without_query(url)))?;
    root_sphere(&tileset["root"]).map_err(|error| format!("{}: {error}", without_query(url)))
}

fn numbers<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let numbers: Option<Vec<f64>> = value.as_array()?.iter().map(Value::as_f64).collect();
    numbers?.try_into().ok()
}

fn root_sphere(root: &Value) -> Result<Sphere, String> {
    let volume = &root["boundingVolume"];
    if let Some(region) = numbers::<6>(&volume["region"]) {
        return Ok(region_sphere(region));
    }
    let transform = match &root["transform"] {
        Value::Null => DMat4::IDENTITY,
        columns => DMat4::from_cols_array(
            &numbers::<16>(columns).ok_or("the root transform is not 16 numbers")?,
        ),
    };
    let (center, half_axes) = if let Some(numbers) = numbers::<12>(&volume["box"]) {
        let vector = |at: usize| DVec3::from_slice(&numbers[at..at + 3]);
        (vector(0), [vector(3), vector(6), vector(9)])
    } else if let Some([x, y, z, radius]) = numbers::<4>(&volume["sphere"]) {
        (
            DVec3::new(x, y, z),
            [DVec3::X * radius, DVec3::ZERO, DVec3::ZERO],
        )
    } else {
        return Err("the root has no bounding volume".into());
    };
    let center = transform.transform_point3(center);
    if center.length() < WGS84_EQUATORIAL_RADIUS_M / 2.0 {
        return Err("the tileset has no position on the earth".into());
    }
    let radius_squared: f64 = half_axes
        .iter()
        .map(|axis| transform.transform_vector3(*axis).length_squared())
        .sum();
    Ok(Sphere {
        center,
        radius: radius_squared.sqrt(),
    })
}

fn region_sphere([west, south, east, north, low, high]: [f64; 6]) -> Sphere {
    let ecef = |longitude: f64, latitude: f64, height: f64| {
        DVec3::from(geodetic_to_ecef(
            latitude.to_degrees(),
            longitude.to_degrees(),
            height,
        ))
    };
    // a region that crosses the 180th meridian has its east below its west
    let east = if east < west {
        east + std::f64::consts::TAU
    } else {
        east
    };
    let center = ecef(
        (west + east) / 2.0,
        (south + north) / 2.0,
        (low + high) / 2.0,
    );
    let corners = [west, east]
        .into_iter()
        .flat_map(|longitude| [south, north].map(|latitude| (longitude, latitude)))
        .flat_map(|(longitude, latitude)| {
            [low, high].map(|height| ecef(longitude, latitude, height))
        });
    Sphere {
        center,
        radius: corners
            .map(|corner| corner.distance(center))
            .fold(0.0, f64::max),
    }
}

pub fn ecef_to_geodetic(point: DVec3) -> Geodetic {
    let from_axis = point.x.hypot(point.y);
    let mut latitude = point.z.atan2(from_axis * (1.0 - WGS84_ECC_SQ));
    // each pass divides the error by about 150
    for _ in 0..8 {
        let sine = latitude.sin();
        let normal = WGS84_EQUATORIAL_RADIUS_M / (1.0 - WGS84_ECC_SQ * sine * sine).sqrt();
        latitude = (point.z + WGS84_ECC_SQ * normal * sine).atan2(from_axis);
    }
    let (sine, cosine) = latitude.sin_cos();
    let height = from_axis * cosine + point.z * sine
        - WGS84_EQUATORIAL_RADIUS_M * (1.0 - WGS84_ECC_SQ * sine * sine).sqrt();
    Geodetic {
        latitude: latitude.to_degrees(),
        longitude: point.y.atan2(point.x).to_degrees(),
        height,
    }
}

pub fn enclosing_sphere(spheres: &[Sphere]) -> Sphere {
    let low = spheres
        .iter()
        .map(|sphere| sphere.center - sphere.radius)
        .fold(DVec3::INFINITY, DVec3::min);
    let high = spheres
        .iter()
        .map(|sphere| sphere.center + sphere.radius)
        .fold(DVec3::NEG_INFINITY, DVec3::max);
    let center = (low + high) / 2.0;
    let radius = spheres
        .iter()
        .map(|sphere| sphere.center.distance(center) + sphere.radius)
        .fold(0.0, f64::max);
    Sphere { center, radius }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn geodetic_positions_survive_a_round_trip() {
        for (latitude, longitude, height) in [
            (48.1376, 11.58, 519.0),
            (-33.9, -179.5, -40.0),
            (90.0, 0.0, 12.0),
            (0.0, 0.0, 9000.0),
        ] {
            let ecef = DVec3::from(geodetic_to_ecef(latitude, longitude, height));
            let back = ecef_to_geodetic(ecef);
            assert!((back.latitude - latitude).abs() < 1e-9, "{}", back.latitude);
            assert!((back.height - height).abs() < 1e-6, "{}", back.height);
            if latitude < 90.0 {
                assert!((back.longitude - longitude).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn the_root_transform_moves_and_scales_a_box() {
        let [x, y, z] = [4_177_000.0, 856_000.0, 4_727_000.0];
        let root = json!({
            "boundingVolume": { "box": [10, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 0] },
            "transform": [2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0, x, y, z, 1],
        });
        let sphere = root_sphere(&root).unwrap();
        assert_eq!(sphere.center, DVec3::new(x + 20.0, y, z));
        assert_eq!(sphere.radius, 10.0);
    }

    #[test]
    fn a_region_gives_the_same_place_as_its_corners() {
        let [west, south, east, north] =
            [11.57f64, 48.13, 11.59, 48.15].map(|degrees| degrees.to_radians());
        let root = json!({
            "boundingVolume": { "region": [west, south, east, north, 500.0, 540.0] },
        });
        let sphere = root_sphere(&root).unwrap();
        let place = ecef_to_geodetic(sphere.center);
        assert!((place.latitude - 48.14).abs() < 1e-9);
        assert!((place.longitude - 11.58).abs() < 1e-9);
        assert!((place.height - 520.0).abs() < 1e-3);
        assert!(
            (1300.0..1400.0).contains(&sphere.radius),
            "{}",
            sphere.radius
        );
    }

    #[test]
    fn a_model_without_a_place_is_refused() {
        let local = json!({ "boundingVolume": { "sphere": [0, 0, 0, 50] } });
        assert!(root_sphere(&local).unwrap_err().contains("no position"));
        assert!(root_sphere(&json!({})).is_err());
    }

    #[test]
    fn the_enclosing_sphere_reaches_every_model() {
        let spheres = [(0.0, 10.0), (100.0, 30.0)].map(|(x, radius)| Sphere {
            center: DVec3::X * x,
            radius,
        });
        let all = enclosing_sphere(&spheres);
        assert_eq!(all.center.x, 60.0);
        assert_eq!(all.radius, 70.0);
    }
}
