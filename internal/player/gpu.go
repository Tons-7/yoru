package player

import (
	"fmt"
	"math"
	"strings"
)

const (
	VendorNVIDIA = 0x10de
	VendorIntel  = 0x8086
	VendorAMD    = 0x1002
)

type Card struct {
	Vendor uint32
	Name   string
}

type GPUVideo struct {
	Upscale    string `json:"upscale"`
	VLC        bool   `json:"vlc"`
	RTX        bool   `json:"rtx"`
	HDR        bool   `json:"hdr"`
	UpscaleOff bool   `json:"upscaleOff,omitempty"`
	HDROff     bool   `json:"hdrOff,omitempty"`
	RTXSecond  bool   `json:"rtxSecond,omitempty"`
}

type rtxSwitch struct{ known, on bool }

var (
	graphicsCards = listGraphicsCards
	displayHDR    = windowsHDR
	driverVideo   = driverVideoHere
	rtxSwitches   = readRTXSwitches
)

func GPUVideoHere() *GPUVideo {
	if !driverVideo {
		return nil
	}
	cards := graphicsCards()
	mode, _ := mpvDriver(cards)
	out := &GPUVideo{Upscale: mode, HDR: displayHDR()}
	for i, c := range cards {
		switch {
		case isRTX(c):
			if !out.RTX {
				out.RTXSecond = i > 0
				upscale, hdr := rtxSwitches(c.Name)
				out.UpscaleOff, out.HDROff = upscale.known && !upscale.on, hdr.known && !hdr.on
			}
			out.RTX, out.VLC = true, true
		case c.Vendor == VendorIntel || c.Vendor == VendorAMD:
			out.VLC = true
		}
	}
	return out
}

func isRTX(c Card) bool {
	return c.Vendor == VendorNVIDIA && strings.Contains(c.Name, "RTX")
}

func mpvDriver(cards []Card) (mode, adapter string) {
	for _, c := range cards {
		if isRTX(c) {
			return "nvidia", c.Name
		}
	}
	for _, c := range cards {
		if c.Vendor == VendorIntel && strings.Contains(c.Name, "Arc") {
			return "intel", c.Name
		}
	}
	return "", ""
}

const (
	driverLabel    = "@yoru-gpu"
	trueHDR        = "nvidia-true-hdr"
	sdrWhite       = 203
	maxDriverScale = 4
)

type driverState struct {
	mode, adapter    string
	upscale, hdr     bool
	videoW, videoH   int
	gamma            string
	screenW, screenH int
	peak             float64
	applied          string
	asked            int64
}

func (d driverState) filter() string {
	var opts []string
	if d.upscale && d.videoW > 0 && d.videoH > 0 && d.screenW > 0 && d.screenH > 0 {
		s := min(float64(d.screenW)/float64(d.videoW), float64(d.screenH)/float64(d.videoH), maxDriverScale)
		if s > 1.01 {
			opts = append(opts, "scaling-mode="+d.mode, fmt.Sprintf("scale=%.4f", math.Ceil(s*10000)/10000))
		}
	}
	if d.hdr && d.mode == "nvidia" && d.peak > sdrWhite && d.gamma != "" && d.gamma != "pq" && d.gamma != "hlg" {
		opts = append(opts, trueHDR)
	}
	if len(opts) == 0 {
		return ""
	}
	return "d3d11vpp=" + strings.Join(opts, ":")
}

func atLeast(have, want [3]int) bool {
	for i := range have {
		if have[i] != want[i] {
			return have[i] > want[i]
		}
	}
	return true
}
