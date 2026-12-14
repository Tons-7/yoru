package player

import (
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

const driverVideoHere = true

var (
	dxgi               = windows.NewLazySystemDLL("dxgi.dll")
	createDXGIFactory1 = dxgi.NewProc("CreateDXGIFactory1")

	user32                      = windows.NewLazySystemDLL("user32.dll")
	getDisplayConfigBufferSizes = user32.NewProc("GetDisplayConfigBufferSizes")
	queryDisplayConfig          = user32.NewProc("QueryDisplayConfig")
	displayConfigGetDeviceInfo  = user32.NewProc("DisplayConfigGetDeviceInfo")
)

var iidDXGIFactory1 = windows.GUID{Data1: 0x770aae78, Data2: 0xf26f, Data3: 0x4dba,
	Data4: [8]byte{0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87}}

const (
	comRelease            = 2
	factoryEnumAdapters1  = 12
	adapterGetDesc1       = 10
	adapterFlagSoftware   = 2
	qdcOnlyActivePaths    = 2
	infoAdvancedColor     = 9
	infoAdvancedColor2    = 15
	colorModeHDR          = 2
	advancedColorEnabled  = 1 << 1
	wideColorEnforced     = 1 << 2
	errInsufficientBuffer = 122
)

type comObject struct{ vtbl *[16]uintptr }

func (o *comObject) call(index int, args ...uintptr) uintptr {
	r, _, _ := syscall.SyscallN(o.vtbl[index], append([]uintptr{uintptr(unsafe.Pointer(o))}, args...)...)
	return r
}

type luid struct {
	low  uint32
	high int32
}

type adapterDesc1 struct {
	description                                                     [128]uint16
	vendor, device, subSys, revision                                uint32
	dedicatedVideoMemory, dedicatedSystemMemory, sharedSystemMemory uintptr
	adapter                                                         luid
	flags                                                           uint32
}

func listGraphicsCards() []Card {
	if createDXGIFactory1.Find() != nil {
		return nil
	}
	var factory *comObject
	if hr, _, _ := createDXGIFactory1.Call(uintptr(unsafe.Pointer(&iidDXGIFactory1)), uintptr(unsafe.Pointer(&factory))); hr != 0 || factory == nil {
		return nil
	}
	defer factory.call(comRelease)
	var cards []Card
	for i := uintptr(0); ; i++ {
		var adapter *comObject
		if hr := factory.call(factoryEnumAdapters1, i, uintptr(unsafe.Pointer(&adapter))); hr != 0 || adapter == nil {
			return cards
		}
		var desc adapterDesc1
		hr := adapter.call(adapterGetDesc1, uintptr(unsafe.Pointer(&desc)))
		adapter.call(comRelease)
		if hr == 0 && desc.flags&adapterFlagSoftware == 0 {
			cards = append(cards, Card{Vendor: desc.vendor, Name: windows.UTF16ToString(desc.description[:])})
		}
	}
}

type pathInfo struct {
	sourceAdapter                       luid
	sourceID, sourceMode, sourceStatus  uint32
	targetAdapter                       luid
	targetID, targetMode                uint32
	outputTechnology, rotation, scaling uint32
	refreshNum, refreshDen              uint32
	scanLineOrdering                    uint32
	targetAvailable                     int32
	targetStatus, flags                 uint32
}

type deviceInfoHeader struct {
	kind, size uint32
	adapter    luid
	id         uint32
}

type advancedColorInfo struct {
	header                                    deviceInfoHeader
	value, colorEncoding, bitsPerColorChannel uint32
}

type advancedColorInfo2 struct {
	header                                                     deviceInfoHeader
	value, colorEncoding, bitsPerColorChannel, activeColorMode uint32
}

func windowsHDR() bool {
	for range 3 {
		var paths, modes uint32
		if r, _, _ := getDisplayConfigBufferSizes.Call(qdcOnlyActivePaths, uintptr(unsafe.Pointer(&paths)), uintptr(unsafe.Pointer(&modes))); r != 0 || paths == 0 {
			return false
		}
		pathBuf := make([]pathInfo, paths)
		modeBuf := make([][64]byte, max(modes, 1))
		r, _, _ := queryDisplayConfig.Call(qdcOnlyActivePaths,
			uintptr(unsafe.Pointer(&paths)), uintptr(unsafe.Pointer(&pathBuf[0])),
			uintptr(unsafe.Pointer(&modes)), uintptr(unsafe.Pointer(&modeBuf[0])), 0)
		if r == errInsufficientBuffer {
			continue
		}
		if r != 0 {
			return false
		}
		for _, p := range pathBuf[:paths] {
			if hdrOn(p.targetAdapter, p.targetID) {
				return true
			}
		}
		return false
	}
	return false
}

func hdrOn(adapter luid, id uint32) bool {
	two := advancedColorInfo2{header: deviceInfoHeader{kind: infoAdvancedColor2, size: uint32(unsafe.Sizeof(advancedColorInfo2{})), adapter: adapter, id: id}}
	if r, _, _ := displayConfigGetDeviceInfo.Call(uintptr(unsafe.Pointer(&two))); r == 0 {
		return two.activeColorMode == colorModeHDR
	}
	one := advancedColorInfo{header: deviceInfoHeader{kind: infoAdvancedColor, size: uint32(unsafe.Sizeof(advancedColorInfo{})), adapter: adapter, id: id}}
	if r, _, _ := displayConfigGetDeviceInfo.Call(uintptr(unsafe.Pointer(&one))); r == 0 {
		return one.value&advancedColorEnabled != 0 && one.value&wideColorEnforced == 0
	}
	return false
}

const displayAdapters = `SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}`

func readRTXSwitches(card string) (upscale, hdr rtxSwitch) {
	class, err := registry.OpenKey(registry.LOCAL_MACHINE, displayAdapters, registry.ENUMERATE_SUB_KEYS)
	if err != nil {
		return
	}
	defer class.Close()
	names, _ := class.ReadSubKeyNames(-1)
	for _, name := range names {
		key, err := registry.OpenKey(class, name, registry.QUERY_VALUE)
		if err != nil {
			continue
		}
		desc, _, _ := key.GetStringValue("DriverDesc")
		provider, _, _ := key.GetStringValue("ProviderName")
		if desc == card && provider == "NVIDIA" {
			upscale, hdr = switchValue(key, "_User_Global_VAL_SuperResolution"), switchValue(key, "_User_Global_VAL_TrueHDR")
			key.Close()
			return
		}
		key.Close()
	}
	return
}

func switchValue(key registry.Key, name string) rtxSwitch {
	v, _, err := key.GetIntegerValue(name)
	if err != nil {
		return rtxSwitch{}
	}
	return rtxSwitch{known: true, on: v != 0}
}

func fileVersion(path string) ([3]int, bool) {
	size, err := windows.GetFileVersionInfoSize(path, nil)
	if err != nil || size == 0 {
		return [3]int{}, false
	}
	buf := make([]byte, size)
	if err := windows.GetFileVersionInfo(path, 0, size, unsafe.Pointer(&buf[0])); err != nil {
		return [3]int{}, false
	}
	var fixed *windows.VS_FIXEDFILEINFO
	var n uint32
	if err := windows.VerQueryValue(unsafe.Pointer(&buf[0]), `\`, unsafe.Pointer(&fixed), &n); err != nil || fixed == nil {
		return [3]int{}, false
	}
	return [3]int{int(fixed.FileVersionMS >> 16), int(fixed.FileVersionMS & 0xffff), int(fixed.FileVersionLS >> 16)}, true
}
