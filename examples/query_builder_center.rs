//! Use the typed QueryBuilder with `out center` to get one representative
//! coordinate per drinking-water fountain (nodes *and* ways) in Vienna.
//! Run: cargo run --example query_builder_center

use overpass_rs::{OutMode, OverpassClient, QueryBuilder, TagFilter};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let query = QueryBuilder::new()
        .timeout(60)
        .area_name("Wien")
        .nwr([TagFilter::eq("amenity", "drinking_water")])
        .out(OutMode::Center)
        .build();
    println!("Generated QL:\n{query}\n");

    let client = OverpassClient::new();
    let response = client.query(&query).await?;

    println!("Got {} elements", response.elements.len());
    for el in response.elements.iter().take(10) {
        // `center()` works for nodes (own position) and, thanks to
        // `out center`, for ways/relations too (bbox centre).
        if let Some(c) = el.center() {
            println!(
                "  {} {:>11} at {:.6},{:.6}",
                el.kind(),
                el.id().unwrap_or_default(),
                c.lat,
                c.lon
            );
        }
    }
    Ok(())
}
