package httpapi

import (
	"example.test/orderdesk/internal/service"
	"example.test/orderdesk/internal/storage"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
)

func TestCreatePersistsAndRejectsInvalidOrder(t *testing.T) {
	path := filepath.Join(t.TempDir(), "orders.json")
	db, err := storage.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	handler := Handler(service.Orders{Repository: db})
	r := httptest.NewRequest("POST", "/api/orders", strings.NewReader(`{"customer":" Alice ","lines":[{"sku":"pen","quantity":3}]}`))
	w := httptest.NewRecorder()
	handler.ServeHTTP(w, r)
	if w.Code != 201 {
		t.Fatal(w.Code, w.Body.String())
	}
	reopened, err := storage.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	orders := reopened.List()
	if len(orders) != 1 || orders[0].TotalCents != 450 || orders[0].Customer != "Alice" {
		t.Fatal(orders)
	}
	w = httptest.NewRecorder()
	handler.ServeHTTP(w, httptest.NewRequest("POST", "/api/orders", strings.NewReader(`{}`)))
	if w.Code != 400 {
		t.Fatal(w.Code)
	}
}
