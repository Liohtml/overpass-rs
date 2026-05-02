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
    for el in r.elements.iter().take(10) {
        println!(
            "  {} {} – {:?}",
            el.kind(),
            el.id(),
            el.tag("name").unwrap_or("(no name)")
        );
    }
    Ok(())
}
