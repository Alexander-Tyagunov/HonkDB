package lobsterdb_test

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"

	lobsterdb "github.com/Alexander-Tyagunov/LobsterDB/sdks/go"
)

// TestServer_Examples runs each example. TestReadme compares the README with their text.

func Example() {
	db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	result, err := db.Query(context.Background(), lobsterdb.Query{
		Text: "products | sort -price | take 2 | select name, price",
	})
	if err != nil {
		log.Fatal(err)
	}
	for _, row := range result.Rows {
		fmt.Println(row[0], row[1])
	}
}

func Example_write() {
	db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	price, err := lobsterdb.ParseDecimal("24.50")
	if err != nil {
		log.Fatal(err)
	}
	saved, err := db.Write(context.Background(), []lobsterdb.Change{
		lobsterdb.Insert("products", lobsterdb.Record{"name": "Lamp", "price": price}),
	}, &lobsterdb.WriteOptions{Reason: "new in the shop"})
	if errors.Is(err, lobsterdb.ErrUnknownOutcome) {
		log.Fatal("The lamp can be saved or not. Look before you send it again.")
	}
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println(len(saved.InsertedIDs))
}

func Example_download() {
	db, err := lobsterdb.New("http://127.0.0.1:7600", os.Getenv("LOBSTER_TOKEN"))
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	file, err := db.DownloadFile(context.Background(),
		lobsterdb.FilePlace{Collection: "products", ID: 1, Field: "manual"})
	if err != nil {
		log.Fatal(err)
	}
	// O_EXCL does not replace a file that exists.
	out, err := os.OpenFile("manual.txt", os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		log.Fatal(err)
	}
	if _, err = out.Write(file.Content); err != nil {
		log.Fatal(err)
	}
	if err = out.Close(); err != nil {
		log.Fatal(err)
	}
}
