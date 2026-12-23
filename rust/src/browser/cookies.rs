//! The cookies of a context, read and set without its localStorage.

use super::{BrowserContext, Page};
use crate::error::Result;
use crate::state::cookies::{self, Cookie};

impl BrowserContext<'_> {
    /// The context's cookies, for every site.
    ///
    /// # Errors
    /// Returns an error if the browser cannot list them.
    pub fn cookies(&self) -> Result<Vec<Cookie>> {
        self.browser.connection.doing("reading the cookies");
        cookies::all(&mut self.browser.connection.clone(), Some(&self.id))
    }

    /// Sets `cookies` in the context. Each needs a `url` or a `domain`.
    ///
    /// # Errors
    /// Returns an error if the browser refuses one, as for a cookie without either.
    pub fn set_cookies(&self, cookies: &[Cookie]) -> Result<()> {
        self.browser.connection.doing("setting cookies");
        cookies::put(
            &mut self.browser.connection.clone(),
            Some(&self.id),
            cookies,
        )
    }
}

impl Page<'_> {
    /// The cookies of the page's context, for every site.
    ///
    /// # Errors
    /// Returns an error if the browser cannot list them.
    pub fn cookies(&self) -> Result<Vec<Cookie>> {
        self.browser.connection.doing("reading the cookies");
        let context = self.tab.context.as_deref();
        cookies::all(&mut self.browser.connection.clone(), context)
    }

    /// Sets `cookies` in the page's context, before [`Page::goto`] sends them. Each needs a
    /// `url` or a `domain`.
    ///
    /// # Errors
    /// Returns an error if the browser refuses one, as for a cookie without either.
    pub fn set_cookies(&self, cookies: &[Cookie]) -> Result<()> {
        self.browser.connection.doing("setting cookies");
        let context = self.tab.context.as_deref();
        cookies::put(&mut self.browser.connection.clone(), context, cookies)
    }
}

#[cfg(test)]
mod tests {
    use crate::browser::{Context, launch};
    use crate::state::cookies::Cookie;
    use crate::testing;

    #[test]
    fn cookies_set_before_a_page_loads_reach_its_site_and_stay_in_its_context() {
        let site = format!(
            "http://127.0.0.1:{}/",
            testing::serve(|_, _| "<p>site</p>".to_owned())
        );
        let browser = launch().unwrap();
        let context = browser.context(Context::default()).unwrap();
        let cookie = Cookie {
            url: Some(site.clone()),
            ..Cookie::new("login", "ada")
        };
        context.set_cookies(std::slice::from_ref(&cookie)).unwrap();
        let mut page = context.new_page().unwrap();
        page.goto(&site).unwrap();
        assert_eq!(page.evaluate("document.cookie").unwrap(), "login=ada");
        assert_eq!(page.cookies().unwrap(), context.cookies().unwrap());
        let mut other = browser.new_page().unwrap();
        assert_eq!(other.cookies().unwrap(), []);
        other.set_cookies(&[cookie]).unwrap();
        other.goto(&site).unwrap();
        assert_eq!(other.cookies().unwrap()[0].value, "ada");
        context.set_cookies(&[Cookie::new("a", "b")]).unwrap_err();
        assert_ne!(page.id(), other.id());
    }
}
