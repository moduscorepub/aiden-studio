The three regions of one inline surface, from protocol/surfaces.md
"Regions": a transcript in main, an editor and a status strip in the dock,
an overlay in the layer. Only lines holding tsp;<verb>; are fed.
<meta name="width" content="520">

→ ESC _ tsp;o;{"id":"s1","mode":"inline"} ESC \
→ ESC _ tsp;f;{"sf":"s1","s":1,"ops":[["add","main","s1",null,{"id":"main","k":"col","c":[{"id":"m1","k":"text","p":{"text":"Checked 214 crates."}},{"id":"m2","k":"text","p":{"text":"Cargo.lock pins serde 1.0.219."}},{"id":"m3","k":"text","p":{"text":"serde 1.0.228 is out."}},{"id":"m4","k":"text","p":{"text":"Run cargo update -p serde?"}}]}],["add","dock","s1",null,{"id":"dock","k":"col","c":[{"id":"ed","k":"editor","p":{"placeholder":"Ask anything"}},{"id":"bar","k":"status","c":[{"id":"br","k":"seg","p":{"icon":"branch","text":"main"}},{"id":"st","k":"seg","p":{"side":"right","text":"ready"}}]}]}],["add","layer","s1",null,{"id":"layer","k":"col","c":[{"id":"ask","k":"overlay","p":{"anchor":"top","size":"sm","head":[{"t":"Update serde"}]},"c":[{"id":"ask.t","k":"text","p":{"text":"1.0.219 → 1.0.228"}}]}]}],["focus","ed"]]} ESC \
