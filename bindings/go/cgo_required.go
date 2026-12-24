//go:build !cgo

package click

// Fail clearly instead of exposing a partial implementation when cgo is off.
const clickRequiresCGOAndTargetMatchingNativeArtifacts = 1

var _ [0 - clickRequiresCGOAndTargetMatchingNativeArtifacts]byte
