package httpapi

import (
	"encoding/json"
	"errors"
	"example.test/orderdesk/internal/domain"
	"example.test/orderdesk/internal/service"
	"io"
	"net/http"
)

func Handler(s service.Orders) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /api/health", func(w http.ResponseWriter, r *http.Request) { write(w, 200, map[string]string{"status": "ok"}) })
	mux.HandleFunc("GET /api/orders", func(w http.ResponseWriter, r *http.Request) { write(w, 200, s.Repository.List()) })
	mux.HandleFunc("POST /api/orders", func(w http.ResponseWriter, r *http.Request) {
		decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1048576))
		var input domain.NewOrder
		if decoder.Decode(&input) != nil {
			write(w, 400, map[string]string{"error": "invalid JSON"})
			return
		}
		var trailing any
		if decoder.Decode(&trailing) != io.EOF {
			write(w, 400, map[string]string{"error": "trailing JSON"})
			return
		}
		order, err := s.Create(input)
		if errors.Is(err, service.ErrInvalid) {
			write(w, 400, map[string]string{"error": "invalid order"})
			return
		}
		if err != nil {
			write(w, 500, map[string]string{"error": "storage unavailable"})
			return
		}
		write(w, 201, order)
	})
	return mux
}
func write(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(value)
}
