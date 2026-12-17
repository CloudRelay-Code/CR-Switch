package agent

import "testing"

func TestDispatch(t *testing.T) {
	for _, c := range []struct {
		host, method, path string
		want               action
	}{
		{"api2.cursor.sh", "POST", "/aiserver.v1.AiService/AvailableModels", catalog},
		{"api2direct.cursor.sh", "POST", "/agent.v1.AgentService/Run", classic},
		{"api2.cursor.sh", "POST", "/aiserver.v1.InferenceService/RunInference", inference},
		{"api2.cursor.sh", "POST", "/aiserver.v1.BidiService/BidiAppend", appendRPC},
		{"api2.cursor.sh", "POST", "/agent.v1.AgentService/RunNew", reject},
		{"api2.cursor.sh", "POST", "/aiserver.v1.AiService/StreamChat", reject},
		{"api2.cursor.sh", "POST", "/aiserver.v1.UnknownService/Run", reject},
		{"api2.cursor.sh", "POST", "/aiserver.v1.AuthService/RefreshToken", official},
		{"api2.cursor.sh", "POST", "/other", reject},
		{"api2.cursor.sh", "GET", "/auth/poll", official},
		{"authenticator.cursor.sh", "POST", "/oauth/token", tunnel},
		{"api2.cursor.sh.other.test", "POST", "/agent.v1.AgentService/Run", tunnel},
	} {
		if got := classify(c.host, c.method, c.path); got != c.want {
			t.Errorf("%+v got %d", c, got)
		}
	}
}
