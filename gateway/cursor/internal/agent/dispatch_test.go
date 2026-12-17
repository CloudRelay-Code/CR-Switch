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

func TestDedicatedAgentHostsCannotTunnelInference(t *testing.T) {
	for _, host := range []string{"agent.api5.cursor.sh", "agentn.api5.cursor.sh", "agent-gcpp-uswest.api5.cursor.sh", "agentn-gcpp-uswest.api5.cursor.sh", "agentn-gcpp-eucentral.api5.cursor.sh", "agentn-gcpp-apsoutheast.api5.cursor.sh"} {
		if classify(host, "POST", "/aiserver.v1.InferenceService/RunInference") != inference || classify(host, "POST", "/agent.v1.AgentService/Run") != classic {
			t.Errorf("missing Agent route for %q", host)
		}
		if classify(host, "POST", "/aiserver.v1.AuthService/GetEmail") != reject {
			t.Errorf("official dispatch on dedicated host %q", host)
		}
	}
	for _, host := range []string{"api5.cursor.sh", "new-agent.api5.cursor.sh"} {
		if classify(host, "POST", "/agent.v1.AgentService/Run") != reject {
			t.Error("unknown Agent endpoint allowed")
		}
	}
	for _, host := range []string{"agent.api5.cursor.sh.other.test", "api3.cursor.sh", "authenticator.cursor.sh", "tunnel.cursor.sh"} {
		if classify(host, "POST", "/agent.v1.AgentService/Run") != tunnel {
			t.Error("non-Agent service captured")
		}
	}
}
