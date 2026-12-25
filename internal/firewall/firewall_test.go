package firewall

import (
	"context"
	"encoding/json"
	"os"
	"runtime"
	"strings"
	"testing"
	"time"
)

func TestListsGoOutAsLists(t *testing.T) {
	b, err := json.Marshal(Status{}.Lists())
	if err != nil || !strings.Contains(string(b), `"networks":[]`) || !strings.Contains(string(b), `"program":[]`) {
		t.Errorf("sent as %s (%v)", b, err)
	}
}

func TestReachable(t *testing.T) {
	home := []Network{{Name: "Home", Category: "Private"}}
	cafe := []Network{{Name: "Cafe", Category: "Public"}}
	port := &Rule{Action: "Allow", Profiles: "Private, Domain", Enabled: true}

	cases := []struct {
		name string
		st   Status
		want bool
	}{
		{"private network, port rule", Status{Supported: true, Networks: home, PortRule: port}, true},
		{"public network, private-only rule", Status{Supported: true, Networks: cafe, PortRule: port}, false},
		{"public network, prompt allowed public", Status{Supported: true, Networks: cafe,
			Program: []Rule{{Action: "Allow", Profiles: "Public", Enabled: true}}}, true},
		{"a block rule beats the allow", Status{Supported: true, Networks: home, PortRule: port,
			Program: []Rule{{Action: "Block", Profiles: "Private", Enabled: true}}}, false},
		{"disabled rule counts for nothing", Status{Supported: true, Networks: home,
			PortRule: &Rule{Action: "Allow", Profiles: "Private", Enabled: false}}, false},
		{"no rule at all", Status{Supported: true, Networks: home}, false},
		{"not Windows", Status{}, true},
		{"the profile lets everything in", Status{Supported: true, Networks: home,
			Profiles: []Profile{{Name: "Private", Enabled: true, Inbound: "Allow"}}}, true},
		{"the profile lets everything in, but Yoru is blocked", Status{Supported: true, Networks: home,
			Profiles: []Profile{{Name: "Private", Enabled: true, Inbound: "Allow"}},
			Program:  []Rule{{Action: "Block", Profiles: "Private", Enabled: true}}}, false},
		{"the Windows default", Status{Supported: true, Networks: home,
			Profiles: []Profile{{Name: "Private", Enabled: true, Inbound: "NotConfigured"}}}, false},
	}
	for _, c := range cases {
		if got := c.st.Reachable(); got != c.want {
			t.Errorf("%s: Reachable = %v, want %v", c.name, got, c.want)
		}
	}
	if !(Status{Networks: cafe}).OnPublic() {
		t.Error("a Public network was not noticed")
	}
}

func TestTheMacFirewallStatesAreToldApart(t *testing.T) {
	for state, want := range map[string]string{
		"Firewall is disabled. (State = 0)":                                                    "",
		"Firewall is enabled. (State = 1)":                                                     "asks the first time",
		"Firewall is blocking all non-essential incoming connections. (State = 2)":             "blocks all incoming",
		"Firewall is set to block all non-essential incoming connections":                      "blocks all incoming",
		"Firewall is enabled. Firewall is blocking all non-essential connections. (State = 2)": "blocks all incoming",
	} {
		if got := macFirewall(state).Hint; (got == "") != (want == "") || !strings.Contains(got, want) {
			t.Errorf("%s: %q, want %q", state, got, want)
		}
	}
}

func TestARuleForAnotherProgramIsNotYorus(t *testing.T) {
	const exe = `C:\New\yoru.exe`
	for program, want := range map[string]bool{"": true, "Any": true, `c:\new\yoru.exe`: true, `C:\Old\yoru.exe`: false} {
		if got := (Rule{Program: program}).isFor(exe); got != want {
			t.Errorf("a rule for %q: %v, want %v", program, got, want)
		}
	}
}

func TestKeepFallsBackToEveryNetwork(t *testing.T) {
	st := Status{Networks: []Network{{Name: "Home", Interface: "Wi-Fi"}, {Name: "VPN", Interface: "tun0"}}}
	if got := st.Keep(func(n Network) bool { return n.Interface == "Wi-Fi" }).Networks; len(got) != 1 || got[0].Name != "Home" {
		t.Errorf("kept %+v, want the home network", got)
	}
	if got := st.Keep(func(Network) bool { return false }).Networks; len(got) != 2 {
		t.Errorf("kept %+v when none matched, want all of them", got)
	}
	if got := (Status{}).Keep(func(Network) bool { return true }).Networks; got != nil {
		t.Errorf("made up %+v", got)
	}
}

func TestCheckReadsThisMachine(t *testing.T) {
	if runtime.GOOS != "windows" {
		t.Skip("windows only")
	}
	exe := os.Getenv("YORU_FIREWALL_EXE")
	if exe == "" {
		exe, _ = os.Executable()
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	lan, lanErr := Check(ctx, 4321, exe)
	peers, peersErr := CheckPeers(ctx, 4240, exe)
	for name, c := range map[string]struct {
		st  Status
		err error
	}{"lan": {lan, lanErr}, "peers": {peers, peersErr}} {
		st, err := c.st, c.err
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		if !st.Supported {
			t.Errorf("%s: not marked supported on Windows", name)
		}
		for _, n := range st.Networks {
			if n.Category == "" {
				t.Errorf("%s: network %+v has no category", name, n)
			}
		}
		t.Logf("%s: %+v", name, st)
	}
}

func TestRulesAreJudgedForTheirPortAndProfile(t *testing.T) {
	home := []Network{{Name: "Home", Category: "Private"}}
	peers := Rule{Name: "Yoru peers 4240", Action: "Allow", Profiles: "Any", Enabled: true, LocalPort: "4240", Protocol: "TCP"}
	web := &Rule{Action: "Allow", Profiles: "Private, Domain", Enabled: true, LocalPort: "4321", Protocol: "TCP"}
	publicBlock := Rule{Action: "Block", Profiles: "Public", Enabled: true}

	if (Status{Supported: true, Port: 4321, Networks: home, Program: []Rule{peers}}).Reachable() {
		t.Error("the peer port's rule was taken to open the web port")
	}
	if !(Status{Supported: true, Port: 4321, Networks: home, PortRule: web, Program: []Rule{peers}}).Reachable() {
		t.Error("the web port's own rule was not enough")
	}
	st := Status{Supported: true, Port: 4321, Networks: home, PortRule: web, Program: []Rule{publicBlock}}
	if st.Blocked() || !st.Reachable() {
		t.Error("a Public block rule was read as blocking a Private network")
	}
	cafe := Status{Supported: true, Port: 4321, Networks: []Network{{Name: "Cafe", Category: "Public"}}, PortRule: web, Program: []Rule{publicBlock}}
	if !cafe.Blocked() || cafe.Reachable() {
		t.Error("a Public block rule should block a Public network")
	}
	udp := Rule{Action: "Allow", Profiles: "Any", Enabled: true, LocalPort: "4321", Protocol: "UDP"}
	if (Status{Supported: true, Port: 4321, Networks: home, Program: []Rule{udp}}).Reachable() {
		t.Error("a UDP-only rule was taken to open a TCP port")
	}
}
