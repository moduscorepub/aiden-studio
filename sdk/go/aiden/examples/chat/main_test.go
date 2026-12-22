package main

import (
	"testing"

	"github.rbc.com/aiden/aiden-studio/sdk/go/aiden"
)

func TestDraftEditsCodePoints(t *testing.T) {
	c := new(chat)
	c.insert("A😀界e\u0301")
	c.key(aiden.Key{Name: "home"})
	c.key(aiden.Key{Name: "right"})
	c.key(aiden.Key{Name: "delete"})
	if string(c.draft) != "A界e\u0301" {
		t.Fatal(string(c.draft))
	}
	c.key(aiden.Key{Name: "right"})
	c.key(aiden.Key{Name: "backspace"})
	c.insert("🙂")
	if string(c.draft) != "A🙂e\u0301" || c.cursor != 2 {
		t.Fatal(string(c.draft), c.cursor)
	}
}
