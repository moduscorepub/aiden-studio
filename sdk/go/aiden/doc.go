// Package aiden lets a program running in a terminal pane talk to Aiden over
// the Aiden Surface Protocol (TSP): it describes its UI as a tree of nodes,
// and Aiden lays it out, draws and animates it natively. Outside Aiden the
// same program falls back to plain text.
//
// The package has six layers, each usable without the ones above it:
//
//   - Wire: constants, messages in both directions, Encode (framing and
//     chunking), EncodeBlob, SplitMessage and DecodeEvent.
//   - Input: Parser splits TSP replies, events and DA1 answers out of the
//     pty's input; KeyDecoder turns the rest into Keys.
//   - Nodes: Node, Nodes and View, with Handlers attached to nodes. Typed
//     builders for every kind live in package ui, and for el tags in
//     package el.
//   - Reconcile: Reconciler diffs views into frame ops with ids derived
//     from keys, exactly as Aiden's plugin worker does.
//   - Session: Connect does the hello handshake in raw mode; Session.Open
//     opens surfaces whose Render keeps to credit-based flow control;
//     Session.Next and Session.Run read keys and unhandled events, running
//     node handlers on the reading goroutine; Session.Close restores the
//     terminal.
//   - Helpers: Print shows a static view kept in the scrollback, Ask shows
//     a form and returns its answer, Plain renders a view as text.
//
// A minimal program:
//
//	s, err := aiden.Connect(ctx, aiden.Options{})
//	if errors.Is(err, aiden.ErrUnsupported) {
//		fmt.Print(aiden.Plain(view, 0))
//		return
//	}
//	defer s.Close()
//	sf, _ := s.Open(aiden.SurfaceOptions{Mode: aiden.Flow})
//	_ = sf.Render(aiden.Main(ui.Card{Head: ui.T("Deploy"), Status: ui.Running}))
//	_ = s.Run(ctx, func(in aiden.Input) error {
//		if k, ok := in.(aiden.Key); ok && k.Is("escape") {
//			return aiden.ErrStop
//		}
//		return nil
//	})
//
// Environment: AIDEN_TSP=0 never speaks TSP; AIDEN_TSP_RECORD=<file> appends
// every TSP message as JSONL for Aiden's surface-play; STY and ZELLIJ turn
// TSP off (screen and zellij swallow it); inside tmux (TMUX) a session
// connects only while Aiden draws that tmux session (its @aiden-tsp option).
package aiden
