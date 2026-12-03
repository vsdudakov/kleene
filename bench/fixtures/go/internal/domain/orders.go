package domain

import "errors"

type Line struct {
	SKU      string `json:"sku"`
	Quantity int64  `json:"quantity"`
}
type NewOrder struct {
	Customer string `json:"customer"`
	Lines    []Line `json:"lines"`
}
type Order struct {
	ID         int64  `json:"id"`
	Customer   string `json:"customer"`
	TotalCents int64  `json:"total_cents"`
}

func TotalCents(lines []Line) (int64, error) {
	if len(lines) == 0 {
		return 0, errors.New("order needs items")
	}
	var total int64
	for _, line := range lines {
		price, ok := map[string]int64{"notebook": 700, "pen": 150}[line.SKU]
		if !ok || line.Quantity < 1 || line.Quantity > (1<<63-1-total)/price {
			return 0, errors.New("invalid order line")
		}
		total += price * line.Quantity
	}
	return total, nil
}
