fn main() {
    println!(
        "{}",
        serde_json::to_string_pretty(&gerty::web::openapi()).unwrap()
    );
}
