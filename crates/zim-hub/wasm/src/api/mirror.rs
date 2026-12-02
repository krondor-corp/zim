//! The gateway-publication routes (Bearer). `zim-api` owns the requests;
//! this only adds the SDK's auth and decoding.

use bytes::Bytes;
use reqwest::{Client, RequestBuilder};
use url::Url;
use zim_api::hub::{PublicationRequest, PublicationResponse, PublishRequest, UnpublishRequest};
use zim_api::ApiRequest;

use super::{from_json, no_body, Auth, HubRequest};

impl HubRequest for PublicationRequest {
    type Response = PublicationResponse;
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        ApiRequest::build_request(self, base, client)
    }
    fn decode(bytes: Bytes) -> Result<PublicationResponse, String> {
        from_json(bytes)
    }
}

impl HubRequest for PublishRequest {
    type Response = ();
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        ApiRequest::build_request(self, base, client)
    }
    fn decode(bytes: Bytes) -> Result<(), String> {
        no_body(bytes)
    }
}

impl HubRequest for UnpublishRequest {
    type Response = ();
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        ApiRequest::build_request(self, base, client)
    }
    fn decode(bytes: Bytes) -> Result<(), String> {
        no_body(bytes)
    }
}
