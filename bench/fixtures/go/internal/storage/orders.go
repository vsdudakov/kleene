package storage

import (
	"encoding/json"
	"example.test/orderdesk/internal/domain"
	"os"
	"path/filepath"
	"sync"
)

type Orders struct {
	mu     sync.Mutex
	path   string
	orders []domain.Order
}

func Open(path string) (*Orders, error) {
	db := &Orders{path: path, orders: []domain.Order{}}
	data, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return db, nil
	}
	if err != nil {
		return nil, err
	}
	if err = json.Unmarshal(data, &db.orders); err != nil {
		return nil, err
	}
	return db, nil
}
func (db *Orders) List() []domain.Order {
	db.mu.Lock()
	defer db.mu.Unlock()
	out := make([]domain.Order, len(db.orders))
	for i, o := range db.orders {
		out[len(out)-1-i] = o
	}
	return out
}
func (db *Orders) Create(customer string, total int64) (domain.Order, error) {
	db.mu.Lock()
	defer db.mu.Unlock()
	order := domain.Order{ID: int64(len(db.orders) + 1), Customer: customer, TotalCents: total}
	next := append(append([]domain.Order{}, db.orders...), order)
	data, err := json.Marshal(next)
	if err != nil {
		return domain.Order{}, err
	}
	if err = os.MkdirAll(filepath.Dir(db.path), 0755); err != nil {
		return domain.Order{}, err
	}
	if err = os.WriteFile(db.path+".tmp", data, 0600); err != nil {
		return domain.Order{}, err
	}
	if err = os.Rename(db.path+".tmp", db.path); err != nil {
		return domain.Order{}, err
	}
	db.orders = next
	return order, nil
}
