The session from protocol/index.md, "A whole session". Only the program's
messages are fed; ← lines (Tern's answers) are skipped.
<meta name="width" content="460">

→ ESC _ tsp;q;{"q":"hello","v":[1],"app":"create-app"} ESC \  ESC [ c
→ ESC _ tsp;o;{"id":"pick","mode":"flow","font":"sans"} ESC \
→ ESC _ tsp;f;{"sf":"pick","s":1,"ops":[["add","main","pick",null,{"id":"main","k":"col","c":[{"id":"ask","k":"el","p":{"tag":"form"},"c":[{"id":"q","k":"card","p":{"head":"Which size?","max":{"w":"48ch"}},"c":[{"id":"sizes","k":"row","p":{"gap":"lg"},"c":[{"id":"s","k":"el","p":{"tag":"label"},"c":[{"id":"s.r","k":"el","p":{"tag":"input","type":"radio","name":"size","value":"s"}},{"id":"s.t","k":"el","p":{"tag":"span","text":"Small"}}]},{"id":"m","k":"el","p":{"tag":"label"},"c":[{"id":"m.r","k":"el","p":{"tag":"input","type":"radio","name":"size","value":"m"}},{"id":"m.t","k":"el","p":{"tag":"span","text":"Medium"}}]},{"id":"l","k":"el","p":{"tag":"label"},"c":[{"id":"l.r","k":"el","p":{"tag":"input","type":"radio","name":"size","value":"l"}},{"id":"l.t","k":"el","p":{"tag":"span","text":"Large"}}]}]},{"id":"go","k":"button","p":{"text":"Create","variant":"primary","actions":{"click":"submit"}}}]}]}]}]]} ESC \

The user clicks Large. The renderer can't click, so this frame stands in for
the flip Tern draws locally (the page's transcript has no such frame):
tsp;f;{"sf":"pick","s":2,"ops":[["set","l.r",{"checked":true}]]}

→ ESC _ tsp;x;{"id":"pick","keep":true} ESC \
