package main

import (
	"example.test/orderdesk/internal/httpapi"
	"example.test/orderdesk/internal/service"
	"example.test/orderdesk/internal/storage"
	"log"
	"net/http"
	"os"
	"time"
)

func main() {
	path := os.Getenv("DATA_PATH")
	if path == "" {
		path = "var/orders.json"
	}
	port := os.Getenv("PORT")
	if port == "" {
		port = "8000"
	}
	db, err := storage.Open(path)
	if err != nil {
		log.Fatal(err)
	}
	server := &http.Server{Addr: "127.0.0.1:" + port, Handler: httpapi.Handler(service.Orders{Repository: db}), ReadHeaderTimeout: 5 * time.Second}
	log.Fatal(server.ListenAndServe())
}
