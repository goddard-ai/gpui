gpui: On Windows, PlatformNativeSurface::platform_handle returns a typed COM result. Pass the returned IUnknown directly to the WebView2 composition controller using windows 0.62.
