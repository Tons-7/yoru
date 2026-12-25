package firewall

import (
	"context"
	"encoding/json"
	"fmt"
	"testing"
	"time"
)

func TestThePortRuleNamesItsProgram(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 60*time.Second)
	defer cancel()
	const old = `C:\Old place\yoru.exe`
	stand := "function Get-NetConnectionProfile { }\nfunction Get-NetFirewallProfile { }\n" +
		"function Get-NetFirewallPortFilter { [pscustomobject]@{ LocalPort = '4240'; Protocol = 'TCP' } }\n" +
		"function Get-NetFirewallApplicationFilter { param($Program) if (-not $Program) { [pscustomobject]@{ Program = " + quote(old) + " } } }\n" +
		"function Get-NetFirewallRule { param($DisplayName) if ($DisplayName) { [pscustomobject]@{ DisplayName = $DisplayName; " +
		"Action = 'Allow'; Profile = 'Any'; Enabled = 'True'; Direction = 'Inbound' } } }\n"
	out, err := powershell(ctx, "-EncodedCommand",
		encoded(stand+fmt.Sprintf(statusScript, quote("Yoru"), programFilter(oddPath)))).Output()
	if err != nil {
		t.Fatal(err)
	}
	var raw struct {
		Port []Rule `json:"port"`
	}
	if err := json.Unmarshal(out, &raw); err != nil || len(raw.Port) != 1 || raw.Port[0].Program != old || raw.Port[0].LocalPort != "4240" {
		t.Errorf("read %+v from %s (%v), want the rule with its program", raw.Port, out, err)
	}
}
