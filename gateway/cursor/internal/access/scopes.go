package access

import "crypto/subtle"

// Accepts authenticates one of the two independent gateway interfaces.
func Accepts(scope, supplied, chat, admin string) bool {
	if supplied == "" || chat == "" || admin == "" || chat == admin {
		return false
	}
	switch scope {
	case "admin":
		return subtle.ConstantTimeCompare([]byte(supplied), []byte(admin)) == 1
	case "chat":
		return subtle.ConstantTimeCompare([]byte(supplied), []byte(chat)) == 1
	}
	return false
}
