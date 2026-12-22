package aiden_test

import (
	"context"
	"errors"
	"fmt"

	"github.rbc.com/aiden/aiden-studio/sdk/go/aiden"
	"github.rbc.com/aiden/aiden-studio/sdk/go/aiden/el"
	"github.rbc.com/aiden/aiden-studio/sdk/go/aiden/ui"
)

// Print shows a view in Aiden, or its plain text elsewhere (here: a test's
// stdout is not a terminal).
func ExamplePrint() {
	view := aiden.Main(ui.Card{
		Head:     ui.T("Deploy"),
		Status:   ui.Done,
		Children: ui.Nodes(ui.KV{Items: []ui.Pair{{K: ui.T("service"), V: ui.T("api")}, {K: ui.T("region"), V: ui.T("eu-west-1")}}}),
	})
	if err := aiden.Print(context.Background(), view, aiden.PrintOptions{}); err != nil {
		fmt.Println(err)
	}
	// Output:
	// Deploy (done)
	//   service  api
	//   region   eu-west-1
}

// Ask returns ErrUnsupported without TSP, so the program asks its own way.
func ExampleAsk() {
	form := el.Form{Common: ui.Common{Key: "ask"}, Children: ui.Nodes(
		ui.Card{Head: ui.T("Which size?"), Common: ui.Common{Key: "q", Max: &ui.Bounds{W: ui.Ch(48)}}, Children: ui.Nodes(
			ui.Row{Gap: ui.GapLG, Common: ui.Common{Key: "sizes"}, Children: ui.Nodes(
				el.Label{Children: ui.Nodes(el.Input{Type: el.Radio, Name: "size", Value: "s"}, el.Span{Text: "Small"})},
			)},
			ui.Button{Text: "Create", Variant: ui.ButtonPrimary,
				Common: ui.Common{Key: "go", Actions: &ui.Actions{Click: "submit"}}},
		)},
	)}
	answer, err := aiden.Ask(context.Background(), aiden.Main(form), aiden.AskOptions{Font: aiden.FontSans})
	switch {
	case errors.Is(err, aiden.ErrUnsupported):
		fmt.Println("no TSP: ask on stdin")
	case answer != nil:
		fmt.Println("size:", answer.Values.String("size"))
	}
	// Output: no TSP: ask on stdin
}

// A session renders views into frames and reads keys and events.
func ExampleConnect() {
	ctx := context.Background()
	s, err := aiden.Connect(ctx, aiden.Options{App: "demo"})
	if err != nil {
		fmt.Println(err)
		return
	}
	defer s.Close()
	sf, _ := s.Open(aiden.SurfaceOptions{Mode: aiden.Flow})
	count := 0
	render := func() { _ = sf.Render(aiden.Main(ui.Text{Text: fmt.Sprint("clicked ", count)})) }
	render()
	_ = s.Run(ctx, func(in aiden.Input) error {
		if k, ok := in.(aiden.Key); ok && k.Is("escape") {
			return aiden.ErrStop
		}
		count++
		render()
		return nil
	})
	// Output: aiden: TSP is not available
}

// A reconciler diffs views into frame ops with ids derived from keys.
func ExampleReconciler() {
	r := aiden.NewReconciler("s1")
	_, _ = r.Diff(aiden.Main(ui.Md{Text: "Checking", Common: ui.Common{Key: "m"}}))
	ops, _ := r.Diff(aiden.Main(ui.Md{Text: "Checking the build", Common: ui.Common{Key: "m"}}, ui.Rule{}))
	b, _ := aiden.Marshal(ops)
	fmt.Println(string(b))
	// Output: [["add","main.1","main",null,{"id":"main.1","k":"rule"}],["text","main.m","append"," the build"]]
}

// Handlers attach to nodes; the click action is named for them.
func ExampleHandlers() {
	r := aiden.NewReconciler("s1")
	button := el.Button{Text: "Go", Common: ui.Common{Key: "go", OnClick: func(a *aiden.Action) {}}}
	ops, _ := r.Diff(aiden.Main(button))
	b, _ := aiden.Marshal(ops)
	fmt.Println(string(b))
	// Output: [["add","main","s1",null,{"id":"main","k":"col","c":[{"id":"main.go","k":"el","p":{"actions":{"click":"click"},"key":"go","tag":"button","text":"Go"}}]}]]
}

// The input parser splits TSP events out of keys; the key decoder names keys.
func ExampleParser() {
	var p aiden.Parser
	var d aiden.KeyDecoder
	for _, it := range p.Feed([]byte("a\x1b_tsp;e;{\"ev\":\"ack\",\"sf\":\"s1\",\"s\":3}\x1b\\\x1b[1;5C")) {
		switch {
		case it.Keys != nil:
			for _, k := range d.Feed(it.Keys) {
				fmt.Println("key", k)
			}
		case it.Event != nil:
			if ack, ok := it.Event.(*aiden.Ack); ok {
				fmt.Println("ack", ack.S)
			}
		}
	}
	// Output:
	// key a
	// ack 3
	// key ctrl+right
}

// Plain renders a view as text for output outside Aiden.
func ExamplePlain() {
	fmt.Print(aiden.Plain(aiden.Main(
		ui.Progress{Value: new(0.25), Label: ui.T("uploading")},
		ui.List{Children: ui.Nodes(ui.Item{Label: ui.T("api")}, ui.Item{Label: ui.T("web")})},
	), 0))
	// Output:
	// [#####---------------] 25% uploading
	// - api
	// - web
}
