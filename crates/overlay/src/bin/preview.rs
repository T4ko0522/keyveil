fn main() -> Result<(), String> {
    keyveil_overlay::preview::run(std::env::args().skip(1))
}
