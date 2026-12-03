package service

import (
	"errors"
	"example.test/orderdesk/internal/domain"
	"example.test/orderdesk/internal/storage"
	"strings"
)

type Orders struct{ Repository *storage.Orders }

var ErrInvalid = errors.New("invalid order")

func (s Orders) Create(input domain.NewOrder) (domain.Order, error) {
	customer := strings.TrimSpace(input.Customer)
	if customer == "" {
		return domain.Order{}, ErrInvalid
	}
	total, err := domain.TotalCents(input.Lines)
	if err != nil {
		return domain.Order{}, ErrInvalid
	}
	return s.Repository.Create(customer, total)
}
