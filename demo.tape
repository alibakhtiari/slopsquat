# Charm VHS demo script for slopsquat
# Generate GIF: vhs demo.tape

Output demo.gif

Set FontSize 15
Set Width 1100
Set Height 560
Set Theme "Catppuccin Mocha"
Set Padding 20
Set TypingSpeed 40ms

Type "# Catch hollow AI tests across TypeScript, Python, and Rust"
Enter
Sleep 600ms

Type "./target/release/slopsquat check --only tests tests/fixtures/hollow.test.ts tests/fixtures/test_hollow.py tests/fixtures/hollow_test.rs"
Enter
Sleep 3s

Type "echo \"exit code: $?\""
Enter
Sleep 1.5s

Type "# Emit SARIF 2.1.0 for GitHub Code Scanning"
Enter
Sleep 500ms

Type "./target/release/slopsquat check --only tests --format sarif tests/fixtures/hollow.test.ts | head -n 18"
Enter
Sleep 3s
