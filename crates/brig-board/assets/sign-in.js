{
  const secret = location.hash.slice(1);
  if (secret === "") {
    location.replace("/");
  } else {
    history.replaceState(null, "", location.pathname);
    const form = document.getElementById("sign-in");
    form.elements.link.value = secret;
    form.submit();
  }
}
