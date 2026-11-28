# Record with: vhs docs/demo/demo.tape   (see docs/demo/README.md)
Output docs/demo.gif

Set Shell "bash"
Set FontSize 15
Set Width 1400
Set Height 800
Set Padding 16
Set Theme "Catppuccin Mocha"
Set TypingSpeed 60ms
Set Framerate 24

Hide
Type "export PS1='$ ' PATH=$PWD/target/release:$PATH && cd ${MANTRA_DEMO_WS:-/tmp} && clear"
Enter
Show

Type "mantra postgres://postgres:demo@localhost:5499/shop"
Sleep 400ms
Enter
Sleep 2s

# Explorer: browse the database like a file tree
Type "1"
Sleep 600ms
Down 2
Sleep 400ms
Enter
Sleep 800ms
Down
Sleep 500ms
Down
Sleep 500ms
Down
Sleep 500ms
Enter
Sleep 2s
Type "]"
Sleep 1s
Type "]"
Sleep 1s
Escape
Sleep 600ms

# Editor: write SQL with schema-aware completion
Type "2"
Sleep 400ms
Type "dd"
Sleep 300ms
Type "i"
Type "SELECT c.name, o.status, o.placed_at"
Enter
Type "FROM orders o"
Enter
Type "JOIN customers c ON c.id = o.cus"
Sleep 800ms
Tab
Sleep 500ms
Escape
Type "o"
Type "ORDER BY o.placed_at DESC;"
Sleep 600ms
Escape
Sleep 400ms

# Run the statement under the cursor
Space
Sleep 900ms
Type "r"
Sleep 2s

# Navigate results
Type "jjl"
Sleep 600ms
Type "jl"
Sleep 1.5s

# Fuzzy table finder
Space
Sleep 500ms
Type "ft"
Sleep 600ms
Type "prod"
Sleep 800ms
Enter
Sleep 2.5s

Escape
Type "q"
Sleep 300ms
