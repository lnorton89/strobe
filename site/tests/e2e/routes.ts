/** Every route in the static export, shared by the e2e specs. */
export const ROUTES = [
  { name: "home", path: "/", heading: /Strobe/i, og: "/og-image.jpg", nav: false },
  { name: "download", path: "/download/", heading: /Unzip it and run it/, og: "/download/og-image.jpg", nav: true },
  { name: "guide", path: "/guide/", heading: /Running a show with Strobe/, og: "/guide/og-image.jpg", nav: true },
  { name: "scenes", path: "/scenes/", heading: /Pick a scene and it plays/, og: "/scenes/og-image.jpg", nav: true },
  { name: "compatibility", path: "/compatibility/", heading: /What works, where/, og: "/compatibility/og-image.jpg", nav: true },
  { name: "architecture", path: "/architecture/", heading: /How Strobe is put together/, og: "/architecture/og-image.jpg", nav: true },
  { name: "roadmap", path: "/roadmap/", heading: /What is built/, og: "/roadmap/og-image.jpg", nav: true },
] as const;

export const NAV_ROUTES = ROUTES.filter((route) => route.nav);
