# Ymer: arbetsregler för Claude

## Tester

- Kör **bara** de tester som du har skrivit och testerna för de filer och krates som du har berört (t.ex. `cargo test -p ymer-script --test <fil>`), plus clippy för de berörda krates.
- Kör **inte** hela sviten (`cargo test --workspace`) under bygget.
- I slutet av en fas får en svit köras (hela, eller för de krates som fasen berört). Kör den en gång per fas, inte efter varje uppgift.
- Testfiler körs en i taget. Disken är trång, så städa bara dina egna byggcachar (t.ex. `cargo clean -p <krate>`) och fråga innan du tar bort något annat.
