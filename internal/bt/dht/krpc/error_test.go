package krpc

import (
	"testing"

	"github.com/stretchr/testify/require"
	"yoru/internal/bt/bencode"
)

func TestUnmarshalShortError(t *testing.T) {
	var e Error
	require.NoError(t, bencode.Unmarshal([]byte(`l5:helloe`), &e))
	require.Equal(t, Error{Msg: "hello"}, e)
	require.NoError(t, bencode.Unmarshal([]byte(`le`), &e))
	e = Error{}
	require.NoError(t, bencode.Unmarshal([]byte(`li203e5:helloe`), &e))
	require.Equal(t, Error{Code: 203, Msg: "hello"}, e)
	require.Error(t, bencode.Unmarshal([]byte(`i5e`), &e))
}
