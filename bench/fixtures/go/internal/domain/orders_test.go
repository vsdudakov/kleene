package domain

import "testing"

func TestTotalCents(t *testing.T) {
	got, err := TotalCents([]Line{{"notebook", 3}, {"pen", 2}})
	if err != nil || got != 2400 {
		t.Fatalf("got %d, %v", got, err)
	}
}
func TestInvalidLines(t *testing.T) {
	for _, lines := range [][]Line{nil, {{"pen", 0}}, {{"unknown", 1}}, {{"pen", 1 << 62}}} {
		if _, err := TotalCents(lines); err == nil {
			t.Fatal("accepted invalid lines")
		}
	}
}
