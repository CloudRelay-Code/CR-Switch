// Package store persists a personal gateway's configuration in a private data directory.
package store

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	_ "modernc.org/sqlite"
)

var ErrConflict = errors.New("configuration revision conflict")
var ErrInvalid = errors.New("invalid publication")

type Keys struct {
	Chat  string
	Admin string
}

type Store struct {
	db     *sql.DB
	aead   cipher.AEAD
	master []byte
}

func Init(dir string) (Keys, error) {
	if err := os.MkdirAll(dir, 0700); err != nil {
		return Keys{}, err
	}
	for _, name := range []string{"chat.token", "admin.token", "master.key"} {
		if err := createSecret(dir, name); err != nil {
			return Keys{}, err
		}
	}
	return LoadTokens(dir)
}

// Link an already complete private file into place. Concurrent initialization
// and restarts cannot rotate an existing token or observe a partial write.
func createSecret(dir, name string) error {
	path := filepath.Join(dir, name)
	if _, err := os.Lstat(path); err == nil {
		_, err = readSecret(path)
		return err
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	var raw [32]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return err
	}
	f, err := os.CreateTemp(dir, ".cursor-secret-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.WriteString(hex.EncodeToString(raw[:]) + "\n"); err == nil {
		err = f.Sync()
	}
	if closeErr := f.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		return err
	}
	err = os.Link(f.Name(), path)
	if errors.Is(err, os.ErrExist) {
		_, err = readSecret(path)
	}
	return err
}

func readSecret(path string) (string, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return "", err
	}
	if !info.Mode().IsRegular() || info.Size() > 256 {
		return "", errors.New("invalid gateway secret file")
	}
	b, err := os.ReadFile(path)
	if err != nil {
		return "", err
	}
	s := strings.TrimSpace(string(b))
	v, err := hex.DecodeString(s)
	if err != nil || len(v) != 32 {
		return "", errors.New("invalid gateway secret")
	}
	return s, nil
}

func LoadTokens(dir string) (Keys, error) {
	c, err := readSecret(filepath.Join(dir, "chat.token"))
	if err != nil {
		return Keys{}, err
	}
	a, err := readSecret(filepath.Join(dir, "admin.token"))
	if err != nil {
		return Keys{}, err
	}
	if c == a {
		return Keys{}, errors.New("gateway tokens must differ")
	}
	return Keys{Chat: c, Admin: a}, nil
}

func Open(dir string) (*Store, error) {
	key, err := readSecret(filepath.Join(dir, "master.key"))
	if err != nil {
		return nil, err
	}
	master, err := hex.DecodeString(key)
	if err != nil {
		return nil, err
	}
	block, err := aes.NewCipher(master)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	path := filepath.Join(dir, "gateway.sqlite")
	f, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	if err = f.Close(); err != nil {
		return nil, err
	}
	db, err := sql.Open("sqlite", path)
	if err != nil {
		return nil, err
	}
	db.SetMaxOpenConns(1)
	_, err = db.Exec("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON; " +
		"CREATE TABLE IF NOT EXISTS config_revision (revision INTEGER PRIMARY KEY, operation_id TEXT NOT NULL UNIQUE, payload_mac BLOB NOT NULL, nonce BLOB NOT NULL, sealed_routes BLOB NOT NULL); " +
		"CREATE TABLE IF NOT EXISTS active_config (singleton INTEGER PRIMARY KEY CHECK(singleton=1), revision INTEGER NOT NULL REFERENCES config_revision(revision));")
	if err != nil {
		db.Close()
		return nil, err
	}
	return &Store{db: db, aead: aead, master: master}, nil
}

func (s *Store) Close() error { return s.db.Close() }
func (s *Store) DB() *sql.DB  { return s.db }

func (s *Store) derive(domain string, data []byte) []byte {
	m := hmac.New(sha256.New, s.master)
	m.Write([]byte(domain))
	m.Write([]byte{0})
	m.Write(data)
	return m.Sum(nil)
}

func (s *Store) SessionKey() []byte { return s.derive("cursor-session-v1", nil) }

func associated(operation string, revision int64) []byte {
	return []byte(fmt.Sprintf("cursor-publication-v1/%d/%s", revision, operation))
}

func (s *Store) Publish(op string, expected int64, body []byte) (int64, error) {
	if len(op) == 0 || len(op) > 128 || expected < 0 || len(body) == 0 || len(body) > 1<<20 {
		return 0, ErrInvalid
	}
	mac := s.derive("publication-v1", body)
	tx, err := s.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	var existing int64
	var storedMAC []byte
	err = tx.QueryRow("SELECT revision,payload_mac FROM config_revision WHERE operation_id=?", op).Scan(&existing, &storedMAC)
	if err == nil {
		if !hmac.Equal(storedMAC, mac) {
			return 0, ErrConflict
		}
		return existing, nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return 0, err
	}
	var current int64
	err = tx.QueryRow("SELECT COALESCE((SELECT revision FROM active_config WHERE singleton=1),0)").Scan(&current)
	if err != nil {
		return 0, err
	}
	if current != expected {
		return 0, ErrConflict
	}
	next := current + 1
	nonce := make([]byte, s.aead.NonceSize())
	if _, err = rand.Read(nonce); err != nil {
		return 0, err
	}
	sealed := s.aead.Seal(nil, nonce, body, associated(op, next))
	if _, err = tx.Exec("INSERT INTO config_revision(revision,operation_id,payload_mac,nonce,sealed_routes) VALUES(?,?,?,?,?)", next, op, mac, nonce, sealed); err != nil {
		return 0, err
	}
	if _, err = tx.Exec("INSERT INTO active_config(singleton,revision) VALUES(1,?) ON CONFLICT(singleton) DO UPDATE SET revision=excluded.revision", next); err != nil {
		return 0, err
	}
	if err = tx.Commit(); err != nil {
		return 0, err
	}
	return next, nil
}

func (s *Store) Current() (int64, []byte, error) {
	var rev int64
	var op string
	var mac, nonce, sealed []byte
	err := s.db.QueryRow("SELECT c.revision,c.operation_id,c.payload_mac,c.nonce,c.sealed_routes FROM config_revision c JOIN active_config a ON a.revision=c.revision WHERE a.singleton=1").Scan(&rev, &op, &mac, &nonce, &sealed)
	if errors.Is(err, sql.ErrNoRows) {
		return 0, nil, nil
	}
	if err != nil {
		return 0, nil, err
	}
	if len(nonce) != s.aead.NonceSize() {
		return 0, nil, errors.New("invalid sealed configuration")
	}
	data, err := s.aead.Open(nil, nonce, sealed, associated(op, rev))
	if err != nil {
		return 0, nil, errors.New("configuration could not be decrypted")
	}
	if !bytes.Equal(mac, s.derive("publication-v1", data)) {
		return 0, nil, errors.New("configuration integrity check failed")
	}
	return rev, data, nil
}
