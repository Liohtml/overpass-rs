//! Find all cafes in Berlin via Overpass.
//! Run: cargo run --example cafes_in_berlin

use overpass_rs::OverpassClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = OverpassClient::new();

    let query = r#"
        [out:json][timeout:60];
        area["name"="Berlin"][admin_level=4]->.s;
        (
          node["amenity"="cafe"](area.s);
        );
        out tags;
    "#;

    let r = client.query(query).await?;
    println!("Got {} cafe nodes in Berlin", r.elements.len());
    if let Some(osm3s) = &r.osm3s {
        println!("Data as of: {:?}", osm3s.timestamp_osm_base);
    }
    for el in r.elements.iter().take(10) {
        println!(
            "  {} {} - {}",
            el.kind(),
            el.id().unwrap_or_default(),
            el.name().unwrap_or("(no name)")
        );
    }
    Ok(())
}
